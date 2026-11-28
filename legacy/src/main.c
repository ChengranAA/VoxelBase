#define RAYGUI_IMPLEMENTATION
#define NIFTI_BASE_IMPLEMENTATION
#define NIFTI_ZNZ_IMPLEMENTATION
#define NIFTI_HEADER_IMPLEMENTATION
#define NIFTI_IMAGE_IMPLEMENTATION

#include "app.h"
#include "app_run.h"
#include "app_state.h"
#include "cli/cli.h"
#include "extract/extract.h"
#include "load/loader.h"
#include "plugins/vbl/vbl_bridge.h"
#include "raygui.h"
#include "raylib.h"
#include "render/render.h"

static void configure_theme(void) {
    GuiLoadStyleDefault();
    GuiSetStyle(DEFAULT, BACKGROUND_COLOR, 0x1e1e2eff);
    GuiSetStyle(DEFAULT, BORDER_COLOR_NORMAL, 0x444455ff);
    GuiSetStyle(DEFAULT, BASE_COLOR_NORMAL, 0x2a2a3aff);
    GuiSetStyle(DEFAULT, TEXT_COLOR_NORMAL, 0xc0c0d0ff);
    GuiSetStyle(DEFAULT, TEXT_COLOR_FOCUSED, 0xe0e0f0ff);
    GuiSetStyle(DEFAULT, BORDER_COLOR_FOCUSED, 0x5599ccff);
    GuiSetStyle(LABEL, TEXT_COLOR_NORMAL, 0xc0c0d0ff);
    GuiSetStyle(TOGGLE, BASE_COLOR_NORMAL, 0x2a2a3aff);
    GuiSetStyle(TOGGLE, BASE_COLOR_PRESSED, 0x3a4a5aff);
}

static int prepare_initial_view(App *app) {
    if (app->num_slots == 0) return 1;
    app_select_slot(app, app->active_slot);
    if (!app_init_buffers(app)) return 0;
    extract_slices(app);
    render_and_upload(app, 1);
    return 1;
}

int main(int argc, char **argv) {
    CliArgs args;
    int parse_result = cli_parse(argc, argv, &args);
    if (parse_result == 2) return 0;
    if (parse_result != 0) return 1;

    App app = {0};
    app_init_defaults(&app);
    app.win_w = args.win_w;
    app.win_h = args.win_h;
    if (args.out_dir) snprintf(app.out_dir, sizeof(app.out_dir), "%s", args.out_dir);

    SetConfigFlags(FLAG_WINDOW_RESIZABLE | FLAG_VSYNC_HINT);
    InitWindow(app.win_w, app.win_h, "VoxelBase");
    SetWindowMinSize(600, 400);
    SetTargetFPS(60);
    SetExitKey(0);
    SetTraceLogLevel(LOG_ERROR);
    configure_theme();

    load_slots(&app, &args);
    if (!prepare_initial_view(&app)) {
        app_destroy(&app);
        CloseWindow();
        return 1;
    }

    vbl_bridge_init(&app);
    app_run(&app);
    vbl_bridge_shutdown();
    app_destroy(&app);
    CloseWindow();
    return 0;
}
