// SPDX-License-Identifier: MIT OR Apache-2.0
// The package of the floor check in the CI (tools/floor/prepare.py): a small program built on debian-13 that asks glibc, libm, the Wayland client
// library and libEGL (libglvnd) for something, so that its needs reach the libraries that Panpak takes from the system. It is never run by the check.
#include <EGL/egl.h>
#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <wayland-client.h>

static void global(void *data, struct wl_registry *registry, uint32_t name, const char *interface, uint32_t version) {
    (void)registry;
    (void)name;
    (void)version;
    printf("%s\n", interface);
    ++*(int *)data;
}

static void global_remove(void *data, struct wl_registry *registry, uint32_t name) {
    (void)data;
    (void)registry;
    (void)name;
}

static const struct wl_registry_listener listener = {global, global_remove};

int main(int argc, char **argv) {
    struct wl_display *display = wl_display_connect(NULL);
    if (!display) {
        fprintf(stderr, "no Wayland display\n");
        return 1;
    }
    int count = 0;
    struct wl_registry *registry = wl_display_get_registry(display);
    wl_registry_add_listener(registry, &listener, &count);
    wl_display_roundtrip(display);
    EGLDisplay egl = eglGetDisplay((EGLNativeDisplayType)display);
    EGLint major = 0, minor = 0;
    if (egl != EGL_NO_DISPLAY && eglInitialize(egl, &major, &minor)) {
        printf("EGL %d.%d\n", major, minor);
        eglTerminate(egl);
    }
    printf("%d globals, %.3f\n", count, sqrt(argc > 1 ? atof(argv[1]) : 2.0));
    wl_display_disconnect(display);
    return 0;
}
