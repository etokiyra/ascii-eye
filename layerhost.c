/*
 * layerhost.c - tiny wlr-layer-shell wallpaper host for ASCII Eye.
 *
 * Python renders frames into a shared-memory triple buffer and pokes a pipe.
 * This helper owns the Wayland connection: it creates a background layer
 * surface on the requested output and commits the ready buffer on frame
 * callbacks.  No toolkit, no compositor-side copies, no busy-waiting.
 *
 * Shared file layout:
 *   [0, 4096)                       struct eye_header (32 bytes)
 *   [4096 + slot * slot_size ...)   XRGB8888 pixels, 3 slots
 *
 * Header ownership:
 *   renderer: ready_seq, ready_slot, width, height
 *   host:     busy_mask, committed_seq, host_ready
 */

#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <signal.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/stat.h>
#include <unistd.h>

#include <wayland-client.h>
#include "wlr-layer-shell-unstable-v1-client-protocol.h"

#define EYE_SLOTS 3
#define EYE_HEADER_SIZE 4096u

struct eye_header {
    volatile uint32_t ready_seq;
    volatile uint32_t ready_slot;
    volatile uint32_t busy_mask;
    volatile uint32_t committed_seq;
    volatile uint32_t host_ready;
    volatile uint32_t width;
    volatile uint32_t height;
    volatile uint32_t reserved;
};

struct surface_state;

struct slot_buffer {
    struct wl_buffer *buffer;
    struct surface_state *state;
    uint32_t index;
};

struct surface_state {
    struct wl_display *display;
    struct wl_compositor *compositor;
    struct wl_shm *shm;
    struct zwlr_layer_shell_v1 *layer_shell;
    struct wl_surface *surface;
    struct zwlr_layer_surface_v1 *layer_surface;
    struct wl_callback *frame_cb;
    struct slot_buffer slots[EYE_SLOTS];
    struct eye_header *header;
    uint8_t *mapping;
    size_t map_size;
    int shm_fd;
    int notify_fd;
    int ack_fd;
    uint32_t width;
    uint32_t height;
    uint32_t stride;
    uint32_t slot_size;
    uint32_t committed_seq;
    int initialized;
    int frame_pending;
    int failed;
};

struct output_entry {
    struct wl_output *output;
    char name[128];
    uint32_t global_name;
    struct wl_list link;
};

static volatile sig_atomic_t g_running = 1;
static struct wl_list g_outputs;
static struct surface_state *g_state = NULL;

static void on_signal(int sig) {
    (void)sig;
    g_running = 0;
}

static inline uint32_t load_u32(volatile uint32_t *value) {
    return __atomic_load_n(value, __ATOMIC_ACQUIRE);
}

static inline void store_u32(volatile uint32_t *value, uint32_t new_value) {
    __atomic_store_n(value, new_value, __ATOMIC_RELEASE);
}

static inline void set_busy(struct surface_state *state, uint32_t slot) {
    __atomic_fetch_or(&state->header->busy_mask, (1u << slot), __ATOMIC_RELEASE);
}

static inline void clear_busy(struct surface_state *state, uint32_t slot) {
    __atomic_fetch_and(&state->header->busy_mask, ~(1u << slot), __ATOMIC_RELEASE);
}

static void write_ack(struct surface_state *state) {
    char byte = 1;
    ssize_t written;
    do {
        written = write(state->ack_fd, &byte, 1);
    } while (written < 0 && errno == EINTR);
    /* EAGAIN just means the renderer has not drained yet; it polls the header too. */
}

static void try_commit(struct surface_state *state);

static void on_frame_done(void *data, struct wl_callback *callback, uint32_t time_ms) {
    (void)time_ms;
    struct surface_state *state = data;
    wl_callback_destroy(callback);
    state->frame_cb = NULL;
    state->frame_pending = 0;
    try_commit(state);
}

static const struct wl_callback_listener frame_listener = {
    .done = on_frame_done,
};

static void on_buffer_release(void *data, struct wl_buffer *buffer) {
    (void)buffer;
    struct slot_buffer *slot = data;
    clear_busy(slot->state, slot->index);
}

static const struct wl_buffer_listener buffer_listener = {
    .release = on_buffer_release,
};

static void commit_slot(struct surface_state *state, uint32_t slot, uint32_t seq, int acknowledge) {
    if (state->frame_pending || state->failed) {
        return;
    }
    if (slot >= EYE_SLOTS || state->slots[slot].buffer == NULL) {
        return;
    }
    wl_surface_attach(state->surface, state->slots[slot].buffer, 0, 0);
    wl_surface_damage(state->surface, 0, 0, (int32_t)state->width, (int32_t)state->height);
    struct wl_callback *callback = wl_surface_frame(state->surface);
    wl_callback_add_listener(callback, &frame_listener, state);
    state->frame_cb = callback;
    set_busy(state, slot);
    wl_surface_commit(state->surface);
    wl_display_flush(state->display);
    state->frame_pending = 1;
    if (acknowledge) {
        state->committed_seq = seq;
        store_u32(&state->header->committed_seq, seq);
        write_ack(state);
    }
}

static void try_commit(struct surface_state *state) {
    if (!state || state->failed || !state->initialized || state->frame_pending) {
        return;
    }
    uint32_t seq = load_u32(&state->header->ready_seq);
    if (seq == 0 || seq == state->committed_seq) {
        return;
    }
    uint32_t slot = load_u32(&state->header->ready_slot) % EYE_SLOTS;
    commit_slot(state, slot, seq, 1);
}

static void on_layer_configure(void *data, struct zwlr_layer_surface_v1 *layer_surface,
                               uint32_t serial, uint32_t width, uint32_t height) {
    struct surface_state *state = data;
    zwlr_layer_surface_v1_ack_configure(layer_surface, serial);
    if (width != 0 && height != 0 && (width != state->width || height != state->height)) {
        fprintf(stderr,
                "[layerhost] configure size %ux%u differs from requested %ux%u\n",
                width, height, state->width, state->height);
        state->failed = 1;
        g_running = 0;
        return;
    }
    if (!state->initialized) {
        state->initialized = 1;
        store_u32(&state->header->host_ready, 1);
        fprintf(stderr, "[layerhost] configured %ux%u, background layer ready\n",
                state->width, state->height);
        /* Present the zero-filled slot 0 as an immediate black backdrop. */
        commit_slot(state, 0, 0, 0);
    }
}

static void on_layer_closed(void *data, struct zwlr_layer_surface_v1 *layer_surface) {
    (void)layer_surface;
    struct surface_state *state = data;
    state->failed = 1;
    g_running = 0;
}

static const struct zwlr_layer_surface_v1_listener layer_listener = {
    .configure = on_layer_configure,
    .closed = on_layer_closed,
};

static void on_output_geometry(void *data, struct wl_output *output, int32_t x, int32_t y,
                               int32_t physical_width, int32_t physical_height,
                               int32_t subpixel, const char *make, const char *model,
                               int32_t transform) {
    (void)data; (void)output; (void)x; (void)y; (void)physical_width; (void)physical_height;
    (void)subpixel; (void)make; (void)model; (void)transform;
}

static void on_output_mode(void *data, struct wl_output *output, uint32_t flags,
                           int32_t width, int32_t height, int32_t refresh) {
    (void)data; (void)output; (void)flags; (void)width; (void)height; (void)refresh;
}

static void on_output_done(void *data, struct wl_output *output) {
    (void)data; (void)output;
}

static void on_output_scale(void *data, struct wl_output *output, int32_t factor) {
    (void)data; (void)output; (void)factor;
}

static void on_output_name(void *data, struct wl_output *output, const char *name) {
    (void)output;
    struct output_entry *entry = data;
    snprintf(entry->name, sizeof(entry->name), "%s", name ? name : "");
}

static void on_output_description(void *data, struct wl_output *output, const char *description) {
    (void)data; (void)output; (void)description;
}

static const struct wl_output_listener output_listener = {
    .geometry = on_output_geometry,
    .mode = on_output_mode,
    .done = on_output_done,
    .scale = on_output_scale,
    .name = on_output_name,
    .description = on_output_description,
};

static void on_registry_global(void *data, struct wl_registry *registry, uint32_t name,
                               const char *interface, uint32_t version) {
    struct surface_state *state = data;
    if (strcmp(interface, wl_compositor_interface.name) == 0) {
        uint32_t v = version < 4 ? version : 4;
        state->compositor = wl_registry_bind(registry, name, &wl_compositor_interface, v);
    } else if (strcmp(interface, wl_shm_interface.name) == 0) {
        state->shm = wl_registry_bind(registry, name, &wl_shm_interface, 1);
    } else if (strcmp(interface, zwlr_layer_shell_v1_interface.name) == 0) {
        uint32_t v = version < 4 ? version : 4;
        state->layer_shell = wl_registry_bind(registry, name, &zwlr_layer_shell_v1_interface, v);
    } else if (strcmp(interface, wl_output_interface.name) == 0) {
        struct output_entry *entry = calloc(1, sizeof(*entry));
        if (!entry) {
            return;
        }
        entry->global_name = name;
        uint32_t v = version < 4 ? version : 4;
        entry->output = wl_registry_bind(registry, name, &wl_output_interface, v);
        wl_list_insert(g_outputs.prev, &entry->link);
        wl_output_add_listener(entry->output, &output_listener, entry);
    }
}

static void on_registry_remove(void *data, struct wl_registry *registry, uint32_t name) {
    (void)data; (void)registry; (void)name;
}

static const struct wl_registry_listener registry_listener = {
    .global = on_registry_global,
    .global_remove = on_registry_remove,
};

static void drain_notify(struct surface_state *state) {
    char buffer[256];
    for (;;) {
        ssize_t got = read(state->notify_fd, buffer, sizeof(buffer));
        if (got > 0) {
            continue;
        }
        if (got < 0 && errno == EINTR) {
            continue;
        }
        break;
    }
}

static void destroy_state(struct surface_state *state) {
    if (!state) {
        return;
    }
    for (uint32_t i = 0; i < EYE_SLOTS; i++) {
        if (state->slots[i].buffer) {
            wl_buffer_destroy(state->slots[i].buffer);
        }
    }
    if (state->frame_cb) {
        wl_callback_destroy(state->frame_cb);
    }
    if (state->layer_surface) {
        zwlr_layer_surface_v1_destroy(state->layer_surface);
    }
    if (state->surface) {
        wl_surface_destroy(state->surface);
    }
    if (state->mapping && state->mapping != MAP_FAILED) {
        munmap(state->mapping, state->map_size);
    }
    if (state->shm_fd >= 0) {
        close(state->shm_fd);
    }
    if (state->display) {
        wl_display_disconnect(state->display);
    }
}

int main(int argc, char **argv) {
    const char *shm_path = NULL;
    const char *wanted_output = NULL;
    int notify_fd = -1;
    int ack_fd = -1;
    uint32_t width = 0;
    uint32_t height = 0;

    for (int i = 1; i < argc; i++) {
        if (strcmp(argv[i], "--shm") == 0 && i + 1 < argc) {
            shm_path = argv[++i];
        } else if (strcmp(argv[i], "--output") == 0 && i + 1 < argc) {
            wanted_output = argv[++i];
        } else if (strcmp(argv[i], "--notify-fd") == 0 && i + 1 < argc) {
            notify_fd = atoi(argv[++i]);
        } else if (strcmp(argv[i], "--ack-fd") == 0 && i + 1 < argc) {
            ack_fd = atoi(argv[++i]);
        } else if (strcmp(argv[i], "--width") == 0 && i + 1 < argc) {
            width = (uint32_t)strtoul(argv[++i], NULL, 10);
        } else if (strcmp(argv[i], "--height") == 0 && i + 1 < argc) {
            height = (uint32_t)strtoul(argv[++i], NULL, 10);
        } else {
            fprintf(stderr, "[layerhost] unknown argument: %s\n", argv[i]);
            return 2;
        }
    }
    if (!shm_path || notify_fd < 0 || ack_fd < 0 || width == 0 || height == 0) {
        fprintf(stderr,
                "usage: layerhost --shm PATH --width W --height H --notify-fd FD --ack-fd FD [--output NAME]\n");
        return 2;
    }

    signal(SIGTERM, on_signal);
    signal(SIGINT, on_signal);
    signal(SIGPIPE, SIG_IGN);

    wl_list_init(&g_outputs);
    struct surface_state state;
    memset(&state, 0, sizeof(state));
    g_state = &state;
    state.notify_fd = notify_fd;
    state.ack_fd = ack_fd;
    state.width = width;
    state.height = height;
    state.stride = width * 4u;
    state.slot_size = state.stride * height;
    state.shm_fd = -1;

    int flags = fcntl(notify_fd, F_GETFL, 0);
    if (flags >= 0) {
        fcntl(notify_fd, F_SETFL, flags | O_NONBLOCK);
    }
    flags = fcntl(ack_fd, F_GETFL, 0);
    if (flags >= 0) {
        fcntl(ack_fd, F_SETFL, flags | O_NONBLOCK);
    }

    size_t expected_size = EYE_HEADER_SIZE + (size_t)EYE_SLOTS * state.slot_size;
    state.shm_fd = open(shm_path, O_RDWR | O_CLOEXEC);
    if (state.shm_fd < 0) {
        perror("[layerhost] open shm");
        return 1;
    }
    struct stat st;
    if (fstat(state.shm_fd, &st) != 0 || (size_t)st.st_size < expected_size) {
        fprintf(stderr, "[layerhost] shared file too small (need %zu bytes)\n", expected_size);
        close(state.shm_fd);
        return 1;
    }
    state.mapping = mmap(NULL, expected_size, PROT_READ | PROT_WRITE, MAP_SHARED, state.shm_fd, 0);
    if (state.mapping == MAP_FAILED) {
        perror("[layerhost] mmap");
        close(state.shm_fd);
        return 1;
    }
    state.map_size = expected_size;
    state.header = (struct eye_header *)state.mapping;

    state.display = wl_display_connect(NULL);
    if (!state.display) {
        fprintf(stderr, "[layerhost] cannot connect to Wayland display\n");
        destroy_state(&state);
        return 1;
    }
    struct wl_registry *registry = wl_display_get_registry(state.display);
    wl_registry_add_listener(registry, &registry_listener, &state);
    if (wl_display_roundtrip(state.display) < 0) {
        fprintf(stderr, "[layerhost] registry roundtrip failed\n");
        destroy_state(&state);
        return 1;
    }
    wl_display_roundtrip(state.display); /* collect wl_output.name events */

    if (!state.compositor || !state.shm || !state.layer_shell) {
        fprintf(stderr, "[layerhost] compositor is missing wl_compositor/wl_shm/wlr-layer-shell\n");
        destroy_state(&state);
        return 1;
    }

    struct output_entry *chosen = NULL;
    struct output_entry *entry;
    if (wanted_output && wanted_output[0]) {
        wl_list_for_each(entry, &g_outputs, link) {
            if (strcmp(entry->name, wanted_output) == 0) {
                chosen = entry;
                break;
            }
        }
    }
    if (!chosen) {
        wl_list_for_each(entry, &g_outputs, link) {
            chosen = entry;
            break;
        }
    }
    if (!chosen) {
        fprintf(stderr, "[layerhost] no Wayland output found\n");
        destroy_state(&state);
        return 1;
    }
    if (wanted_output && wanted_output[0] && strcmp(chosen->name, wanted_output) != 0) {
        fprintf(stderr, "[layerhost] output '%s' not found; available:", wanted_output);
        wl_list_for_each(entry, &g_outputs, link) {
            fprintf(stderr, " %s", entry->name[0] ? entry->name : "?");
        }
        fprintf(stderr, "\n");
        destroy_state(&state);
        return 3;
    }

    struct wl_shm_pool *pool = wl_shm_create_pool(state.shm, state.shm_fd, (int32_t)expected_size);
    if (!pool) {
        fprintf(stderr, "[layerhost] wl_shm_create_pool failed\n");
        destroy_state(&state);
        return 1;
    }
    for (uint32_t i = 0; i < EYE_SLOTS; i++) {
        state.slots[i].index = i;
        state.slots[i].state = &state;
        state.slots[i].buffer = wl_shm_pool_create_buffer(
            pool, (int32_t)(EYE_HEADER_SIZE + (size_t)i * state.slot_size),
            (int32_t)state.width, (int32_t)state.height, (int32_t)state.stride,
            WL_SHM_FORMAT_XRGB8888);
        if (!state.slots[i].buffer) {
            fprintf(stderr, "[layerhost] wl_shm_pool_create_buffer failed\n");
            wl_shm_pool_destroy(pool);
            destroy_state(&state);
            return 1;
        }
        wl_buffer_add_listener(state.slots[i].buffer, &buffer_listener, &state.slots[i]);
    }

    state.surface = wl_compositor_create_surface(state.compositor);
    state.layer_surface = zwlr_layer_shell_v1_get_layer_surface(
        state.layer_shell, state.surface, chosen->output,
        ZWLR_LAYER_SHELL_V1_LAYER_BACKGROUND, "ascii-eye:wallpaper");
    if (!state.surface || !state.layer_surface) {
        fprintf(stderr, "[layerhost] could not create layer surface\n");
        wl_shm_pool_destroy(pool);
        destroy_state(&state);
        return 1;
    }
    zwlr_layer_surface_v1_set_size(state.layer_surface, state.width, state.height);
    zwlr_layer_surface_v1_set_anchor(
        state.layer_surface,
        ZWLR_LAYER_SURFACE_V1_ANCHOR_TOP | ZWLR_LAYER_SURFACE_V1_ANCHOR_BOTTOM |
            ZWLR_LAYER_SURFACE_V1_ANCHOR_LEFT | ZWLR_LAYER_SURFACE_V1_ANCHOR_RIGHT);
    zwlr_layer_surface_v1_set_exclusive_zone(state.layer_surface, -1);
    zwlr_layer_surface_v1_set_keyboard_interactivity(
        state.layer_surface, ZWLR_LAYER_SURFACE_V1_KEYBOARD_INTERACTIVITY_NONE);
    zwlr_layer_surface_v1_add_listener(state.layer_surface, &layer_listener, &state);
    wl_surface_commit(state.surface);
    wl_display_flush(state.display);
    fprintf(stderr, "[layerhost] output=%s requested=%ux%u\n",
            chosen->name[0] ? chosen->name : "?", state.width, state.height);

    while (g_running && !state.failed) {
        while (wl_display_prepare_read(state.display) != 0) {
            if (wl_display_dispatch_pending(state.display) < 0) {
                state.failed = 1;
                break;
            }
        }
        if (state.failed) {
            break;
        }
        if (wl_display_flush(state.display) < 0 && errno != EAGAIN) {
            wl_display_cancel_read(state.display);
            state.failed = 1;
            break;
        }
        struct pollfd fds[2];
        fds[0].fd = wl_display_get_fd(state.display);
        fds[0].events = POLLIN;
        fds[0].revents = 0;
        fds[1].fd = state.notify_fd;
        fds[1].events = POLLIN;
        fds[1].revents = 0;
        int ready = poll(fds, 2, 500);
        if (ready < 0) {
            wl_display_cancel_read(state.display);
            if (errno == EINTR) {
                continue;
            }
            perror("[layerhost] poll");
            state.failed = 1;
            break;
        }
        if (fds[0].revents & POLLIN) {
            if (wl_display_read_events(state.display) < 0) {
                state.failed = 1;
                break;
            }
        } else {
            wl_display_cancel_read(state.display);
        }
        if (wl_display_dispatch_pending(state.display) < 0) {
            state.failed = 1;
            break;
        }
        if (fds[0].revents & (POLLERR | POLLHUP)) {
            state.failed = 1;
            break;
        }
        if (fds[1].revents & POLLIN) {
            drain_notify(&state);
        }
        try_commit(&state);
    }

    wl_shm_pool_destroy(pool);
    destroy_state(&state);
    fprintf(stderr, "[layerhost] stopped\n");
    return 0;
}
