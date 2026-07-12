#include <assert.h>
#include <stdio.h>
#include <string.h>
#include <unistd.h>

#define NIFTI_BASE_IMPLEMENTATION
#define NIFTI_ZNZ_IMPLEMENTATION
#define NIFTI_HEADER_IMPLEMENTATION
#define NIFTI_IMAGE_IMPLEMENTATION

#include "app.h"
#include "plugins/vbl/vbl_bridge.h"
#include "plugins/vbl/worker/env.h"

int main(void) {
    App app = {0};
    char path[] = "/tmp/voxelbase-vbl-script-XXXXXX";
    int file = mkstemp(path);
    assert(file >= 0);

    FILE *script = fdopen(file, "w");
    assert(script);
    fputs("42\n"
          "\"ignored\"\n"
          "(vars)\n"
          "(def answer (+ 1 2))\n"
          "(if answer answer 0)\n", script);
    assert(fclose(script) == 0);

    char command[sizeof(path) + 32];
    snprintf(command, sizeof(command), "(load-script \"%s\")", path);

    vbl_bridge_init(&app);
    assert(vbl_bridge_eval(&app, command) == 0);

    Value *answer = env_lookup("answer");
    assert(answer && answer->data && answer->data[0] == 3.0f);
    assert(app.repl_out_count == 2);
    assert(strcmp(app.repl_output[0], "  3") == 0);
    assert(strstr(app.repl_output[1], "[loaded:") != NULL);

    assert(vbl_bridge_eval(&app, "(if 1 (clear))") == 0);
    assert(app.repl_out_count == 1);
    assert(strcmp(app.repl_output[0], "#<nil>") == 0);

    assert(vbl_bridge_eval(&app, "(clear)") == 0);
    assert(app.repl_out_count == 0);

    script = fopen(path, "w");
    assert(script);
    fputs("(clear)\n", script);
    assert(fclose(script) == 0);

    assert(vbl_bridge_eval(&app, command) == 0);
    assert(app.repl_out_count == 2);
    assert(strcmp(app.repl_output[0], "  #<nil>") == 0);
    assert(strstr(app.repl_output[1], "[loaded:") != NULL);

    script = fopen(path, "w");
    assert(script);
    fputs("(if 1 (clear))\n", script);
    assert(fclose(script) == 0);

    assert(vbl_bridge_eval(&app, command) == 0);
    assert(app.repl_out_count == 2);
    assert(strcmp(app.repl_output[0], "  #<nil>") == 0);
    assert(strstr(app.repl_output[1], "[loaded:") != NULL);

    app.repl_out_count = 0;
    assert(vbl_bridge_eval(&app, "(def)") == 0);
    assert(app.repl_out_count == 1);
    assert(strcmp(app.repl_output[0], "  ! ERROR: unknown operation 'def'") == 0);

    app.repl_out_count = 0;
    assert(vbl_bridge_eval(&app, "(if 1)") == 0);
    assert(app.repl_out_count == 1);
    assert(strcmp(app.repl_output[0], "  ! ERROR: unknown operation 'if'") == 0);

    script = fopen(path, "w");
    assert(script);
    fputs("(def)\n", script);
    assert(fclose(script) == 0);

    app.repl_out_count = 0;
    assert(vbl_bridge_eval(&app, command) == 0);
    assert(app.repl_out_count == 2);
    assert(strstr(app.repl_output[0], "[loaded:") != NULL);
    assert(strcmp(app.repl_output[1], "  ! ERROR: unknown operation 'def'") == 0);

    script = fopen(path, "w");
    assert(script);
    fputs("(if 1)\n", script);
    assert(fclose(script) == 0);

    app.repl_out_count = 0;
    assert(vbl_bridge_eval(&app, command) == 0);
    assert(app.repl_out_count == 2);
    assert(strstr(app.repl_output[0], "[loaded:") != NULL);
    assert(strcmp(app.repl_output[1], "  ! ERROR: unknown operation 'if'") == 0);

    assert(vbl_bridge_eval(&app, "(repl-reset)") == 0);
    app.repl_out_count = 0;
    script = fopen(path, "w");
    assert(script);
    fputs("(def x (unknown-op))\n"
          "(vars)\n", script);
    assert(fclose(script) == 0);

    assert(vbl_bridge_eval(&app, command) == 0);
    assert(env_count() == 1);
    assert(app.repl_out_count == 2);
    assert(strstr(app.repl_output[0], "[loaded:") != NULL);
    assert(strcmp(app.repl_output[1], "  ! ERROR: unknown operation 'unknown-op'") == 0);

    app.repl_out_count = 0;
    assert(vbl_bridge_eval(&app, "(vars)") == 0);
    assert(app.repl_out_count == 1);
    assert(strstr(app.repl_output[0], "x") != NULL);
    assert(strstr(app.repl_output[0], "(null)") != NULL);

    vbl_bridge_shutdown();
    assert(unlink(path) == 0);
    return 0;
}
