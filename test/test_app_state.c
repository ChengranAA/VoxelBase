#include <assert.h>
#include <math.h>
#include <string.h>

#define NIFTI_BASE_IMPLEMENTATION
#define NIFTI_ZNZ_IMPLEMENTATION
#define NIFTI_HEADER_IMPLEMENTATION
#define NIFTI_IMAGE_IMPLEMENTATION

#include "app_state.h"

int main(void) {
    App app;
    memset(&app, 0, sizeof(app));

    app.num_slots = 2;
    app.active_slot = 0;
    app.ch_fx = 0.999;
    app.ch_fy = 0.625;
    app.ch_fz = 0.25;

    app.slots[0].nx = 64;
    app.slots[0].ny = 48;
    app.slots[0].nz = 32;

    app.slots[1].nx = 100;
    app.slots[1].ny = 80;
    app.slots[1].nz = 60;
    app.slots[1].cross_sync = 1;
    app.slots[1].cx = 1;
    app.slots[1].cy = 2;
    app.slots[1].cz = 3;

    app_select_slot(&app, 1);

    assert(app.active_slot == 1);
    assert(fabs(app.ch_fx - 0.999) < 1e-9);
    assert(fabs(app.ch_fy - 0.625) < 1e-9);
    assert(fabs(app.ch_fz - 0.25) < 1e-9);
    assert(app.cx == 99);
    assert(app.cy == 50);
    assert(app.cz == 15);
    assert(app.slots[1].cx == 99);
    assert(app.slots[1].cy == 50);
    assert(app.slots[1].cz == 15);
    assert(app.force_texture_recreate == 1);
    assert(app.dirty_slices == 1);

    app.slots[0].cross_sync = 1;
    app.slots[0].nx = 10;
    app.slots[0].ny = 20;
    app.slots[0].nz = 30;
    app_set_crosshair(&app, 200, -4, 80);

    assert(app.cx == 99);
    assert(app.cy == 0);
    assert(app.cz == 59);
    assert(app.slots[0].cx == 9);
    assert(app.slots[0].cy == 0);
    assert(app.slots[0].cz == 29);

    app.cx = 31;
    app.cy = 17;
    app.cz = 9;
    app.ch_fx = 0.31;
    app.ch_fy = 0.17;
    app.ch_fz = 0.09;
    app.slots[0].cross_sync = 0;
    app.slots[0].cx = 4;
    app.slots[0].cy = 5;
    app.slots[0].cz = 6;

    app_select_slot(&app, 0);

    assert(app.active_slot == 0);
    assert(app.cx == 31);
    assert(app.cy == 17);
    assert(app.cz == 9);
    assert(fabs(app.ch_fx - 0.31) < 1e-9);
    assert(fabs(app.ch_fy - 0.17) < 1e-9);
    assert(fabs(app.ch_fz - 0.09) < 1e-9);

    int x, y, z;
    app_get_effective_crosshair(&app, &x, &y, &z);
    assert(x == 4);
    assert(y == 5);
    assert(z == 6);

    return 0;
}
