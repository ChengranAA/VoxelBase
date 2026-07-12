/* VBL runtime ownership: application context, errors, and crash recovery. */
#include <signal.h>
#include <setjmp.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#include "vbl_bridge.h"
#include "vbl_bridge_internal.h"
#include "worker/env.h"
#include "worker/graph.h"
#include "worker/pool.h"

static App *g_app;
static sigjmp_buf g_crash_jmp;
static volatile int g_in_eval;
static char g_error[4096];
static int g_error_length;

static void crash_handler(int signal_number) {
    (void)signal_number;
    if (g_in_eval) siglongjmp(g_crash_jmp, 1);
    _exit(1);
}

static void install_crash_handlers(void) {
    signal(SIGSEGV, crash_handler);
    signal(SIGBUS, crash_handler);
    signal(SIGABRT, crash_handler);
    signal(SIGFPE, crash_handler);
}

App *vbl_bridge_app(void) { return g_app; }
void vbl_bridge_set_app(App *app) { g_app = app; }

void vbl_bridge_write_error(const char *message) {
    int length = (int)strlen(message);
    if (g_error_length + length >= (int)sizeof(g_error) - 1) return;
    memcpy(g_error + g_error_length, message, (size_t)length);
    g_error_length += length;
    g_error[g_error_length] = '\0';
}

void vbl_bridge_clear_error(void) {
    g_error_length = 0;
    g_error[0] = '\0';
}

int vbl_bridge_has_error(void) { return g_error_length > 0; }
const char *vbl_bridge_error(void) { return g_error; }

void vbl_bridge_reset_environment(void) {
    if (g_pool) pool_destroy(g_pool);
    env_shutdown();
    env_init();
    g_pool = pool_create(0);
    graph_set_bridge_hook(vbl_bridge_graph_hook);
}

void vbl_bridge_init(void *app_ptr) {
    vbl_bridge_set_app((App *)app_ptr);
    env_init();
    g_pool = pool_create(0);
    graph_set_bridge_hook(vbl_bridge_graph_hook);
    install_crash_handlers();
}

void vbl_bridge_shutdown(void) {
    if (g_pool) pool_destroy(g_pool);
    g_pool = NULL;
    env_shutdown();
    vbl_bridge_set_app(NULL);
}

int vbl_bridge_eval(void *app_ptr, const char *input) {
    (void)app_ptr;
    vbl_bridge_clear_error();
    g_in_eval = 1;
    if (sigsetjmp(g_crash_jmp, 1) != 0) {
        g_in_eval = 0;
        install_crash_handlers();
        vbl_bridge_reset_environment();
        if (g_app && g_app->repl_out_count < 200)
            snprintf(g_app->repl_output[g_app->repl_out_count++], 128,
                     "  !! CRASH — REPL reset. VBL env cleared.");
        return -1;
    }

    int result = vbl_bridge_evaluate_input(input);
    g_in_eval = 0;
    return result;
}
