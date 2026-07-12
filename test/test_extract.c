#include <assert.h>
#include <stdlib.h>
#include <string.h>

#define NIFTI_BASE_IMPLEMENTATION
#define NIFTI_ZNZ_IMPLEMENTATION
#define NIFTI_HEADER_IMPLEMENTATION
#define NIFTI_IMAGE_IMPLEMENTATION

#include "extract/extract.h"

int main(void) {
    App app;
    memset(&app, 0, sizeof(app));
    app.num_slots = 1;

    ImageSlot *slot = &app.slots[0];
    slot->nx = 4; slot->ny = 4; slot->nz = 1;
    slot->cross_sync = 1;
    slot->num_segs = 1;
    slot->segs[0].enabled = 1;
    slot->segs[0].nx = 2; slot->segs[0].ny = 2; slot->segs[0].nz = 1;
    float segmentation[] = {3, 4, 1, 2};
    slot->segs[0].vol = segmentation;

    app.seg_axial_slice = calloc(16, sizeof(float));
    app.seg_sagittal_slice = calloc(4, sizeof(float));
    app.seg_coronal_slice = calloc(4, sizeof(float));
    assert(app.seg_axial_slice && app.seg_sagittal_slice && app.seg_coronal_slice);

    extract_seg_slices(&app);

    const float expected[] = {
        1, 1, 2, 2,
        1, 1, 2, 2,
        3, 3, 4, 4,
        3, 3, 4, 4,
    };
    for (int i = 0; i < 16; i++) assert(app.seg_axial_slice[i] == expected[i]);

    slot->num_ovls = 1;
    slot->ovls[0].enabled = 1;
    slot->ovls[0].nx = 2; slot->ovls[0].ny = 2; slot->ovls[0].nz = 1;
    float overlay[] = {30, 40, 10, 20};
    slot->ovls[0].vol = overlay;
    app.ovl_axial_slice = calloc(16, sizeof(float));
    app.ovl_sagittal_slice = calloc(4, sizeof(float));
    app.ovl_coronal_slice = calloc(4, sizeof(float));
    assert(app.ovl_axial_slice && app.ovl_sagittal_slice && app.ovl_coronal_slice);

    extract_ovl_slices(&app);

    const float expected_overlay[] = {
        10, 10, 20, 20,
        10, 10, 20, 20,
        30, 30, 40, 40,
        30, 30, 40, 40,
    };
    for (int i = 0; i < 16; i++) assert(app.ovl_axial_slice[i] == expected_overlay[i]);

    free(app.seg_axial_slice);
    free(app.seg_sagittal_slice);
    free(app.seg_coronal_slice);
    free(app.ovl_axial_slice);
    free(app.ovl_sagittal_slice);
    free(app.ovl_coronal_slice);
    return 0;
}
