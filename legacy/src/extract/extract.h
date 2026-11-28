#ifndef VOXELBASE_EXTRACT_EXTRACT_H
#define VOXELBASE_EXTRACT_EXTRACT_H

#include "app.h"

void extract_slices(App *app);
void extract_seg_slices(App *app);
void extract_ovl_slices(App *app);
void extract_seg_attachment_slices(App *app, const Attachment *seg);
void extract_ovl_attachment_slices(App *app, const Attachment *ovl);
void extract_timeseries(App *app);

#endif
