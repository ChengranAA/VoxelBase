/* VoxelBase-facing VBL operations: slots, display, plots, and drift. */
#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "vbl_bridge_internal.h"
#include "worker/ops.h"
#include "worker/types.h"

Value *val_new_slot_ref(int index) {
    App *app = vbl_bridge_app();
    if (!app || index < 0 || index >= app->num_slots) return val_new_nil();
    ImageSlot *slot = &app->slots[index];
    if (!slot->vol) return val_new_nil();

    Value *value = calloc(1, sizeof(Value));
    value->type = slot->nt > 1 ? TYPE_VOLUME4D : TYPE_VOLUME3D;
    value->nx = slot->nx; value->ny = slot->ny; value->nz = slot->nz;
    value->nt = slot->nt > 0 ? slot->nt : 1;
    value->dx = slot->dx; value->dy = slot->dy; value->dz = slot->dz;
    value->tr = slot->tr;
    value->data_len = (int64_t)slot->nx * slot->ny * slot->nz * value->nt;
    value->data = slot->vol;
    value->owns_data = 1; /* ew_bc creates copies instead of mutating slots. */
    value->slot_index = index; /* val_free does not free slot-owned data. */
    snprintf(value->label, sizeof(value->label), "#<slot-ref %d %dx%dx%dx%d>",
             index, slot->nx, slot->ny, slot->nz, value->nt);
    return value;
}

static Value *bridge_op_slot(int argc, Value **args) {
    App *app = vbl_bridge_app();
    if (!app || argc < 1) return val_new_nil();
    if (args[0]->type != TYPE_VOLUME3D || args[0]->nx != 1 ||
        args[0]->ny != 1 || args[0]->nz != 1) {
        vbl_bridge_write_error("ERROR: (slot n) expects integer n\n");
        return val_new_nil();
    }

    int index = (int)(args[0]->data[0] + 0.5f);
    if (index < 0 || index >= app->num_slots) {
        vbl_bridge_write_error("ERROR: slot index out of range\n");
        return val_new_nil();
    }
    ImageSlot *slot = &app->slots[index];
    if (!slot->vol || slot->nx <= 0) {
        vbl_bridge_write_error("ERROR: slot has no volume data\n");
        return val_new_nil();
    }
    if (slot->nt > 1 && slot->loaded_t_count < slot->nt && argc < 2) {
        vbl_bridge_write_error("ERROR: full 4D slot is still loading; use (slot n 0) for t=0 or wait\n");
        return val_new_nil();
    }

    int64_t total = (int64_t)slot->nx * slot->ny * slot->nz *
                    (slot->nt > 1 ? slot->nt : 1);
    int use_ref = total > 200000000;
    int timepoint = -1;
    if (argc >= 2 && args[1]->type == TYPE_VOLUME3D &&
        args[1]->nx == 1 && args[1]->ny == 1 && args[1]->nz == 1)
        timepoint = (int)(args[1]->data[0] + 0.5f);

    if (slot->nt > 1 && timepoint < 0) {
        if (use_ref) return val_new_slot_ref(index);
        return val_new_volume4d_from_buf(slot->nx, slot->ny, slot->nz, slot->nt,
                                         slot->dx, slot->dy, slot->dz, slot->tr, slot->vol);
    }
    if (slot->nt > 1 && timepoint >= 0) {
        int available = slot->loaded_t_count > 0 ? slot->loaded_t_count : slot->nt;
        if (timepoint >= available) {
            vbl_bridge_write_error("ERROR: requested timepoint is not loaded yet\n");
            return val_new_nil();
        }
        int64_t offset = (int64_t)timepoint * slot->nx * slot->ny * slot->nz;
        if (use_ref) {
            Value *reference = val_new_slot_ref(index);
            reference->type = TYPE_VOLUME3D;
            reference->nt = 1;
            reference->data = slot->vol + offset;
            reference->data_len = (int64_t)slot->nx * slot->ny * slot->nz;
            return reference;
        }
        return val_new_volume3d_from_buf(slot->nx, slot->ny, slot->nz,
                                         slot->dx, slot->dy, slot->dz, slot->vol + offset);
    }
    if (use_ref) return val_new_slot_ref(index);
    return val_new_volume3d_from_buf(slot->nx, slot->ny, slot->nz,
                                     slot->dx, slot->dy, slot->dz, slot->vol);
}

static Value *bridge_op_show(int argc, Value **args) {
    App *app = vbl_bridge_app();
    if (argc < 1 || !app) return val_new_nil();
    Value *value = args[0];
    if (!value || !value->data) {
        vbl_bridge_write_error("ERROR: (show) empty value\n");
        return val_new_nil();
    }
    if (app->num_slots >= MAX_SLOTS) {
        vbl_bridge_write_error("ERROR: (show) max slots reached\n");
        return val_new_nil();
    }

    free(app->repl_pending_vol);
    app->repl_pending_vol = NULL;
    int nt = value->nt > 0 ? value->nt : 1;
    int64_t nvox = (int64_t)(value->nx > 0 ? value->nx : 1) *
                   (value->ny > 0 ? value->ny : 1) *
                   (value->nz > 0 ? value->nz : 1) * nt;
    if (nvox < 1) nvox = 1;
    app->repl_pending_vol = malloc((size_t)nvox * sizeof(float));
    if (!app->repl_pending_vol) {
        vbl_bridge_write_error("ERROR: (show) out of memory\n");
        return val_new_nil();
    }
    memcpy(app->repl_pending_vol, value->data, (size_t)nvox * sizeof(float));
    app->repl_pending_nx = value->nx > 0 ? value->nx : 1;
    app->repl_pending_ny = value->ny > 0 ? value->ny : 1;
    app->repl_pending_nz = value->nz > 0 ? value->nz : 1;
    app->repl_pending_nt = nt;
    app->repl_pending_dx = value->dx; app->repl_pending_dy = value->dy;
    app->repl_pending_dz = value->dz; app->repl_pending_tr = value->tr;
    app->repl_pending_has_data = 1;
    if (app->repl_out_count < 200)
        snprintf(app->repl_output[app->repl_out_count++], 128,
                 "  [show] %dx%dx%dx%d", value->nx, value->ny, value->nz, nt);
    return val_new_nil();
}

static const Color plot_palette[] = {
    {100,220,180,255}, {255,180,80,255}, {220,100,160,255},
    {80,180,255,255}, {180,255,100,255}, {255,130,100,255},
    {160,130,255,255}, {255,220,60,255},
};

static void plot_add_series(App *app, Value *ys, Value *xs, const char *name) {
    int series_index = app->plot_series_count;
    if (series_index >= MAX_PLOT_SERIES) {
        vbl_bridge_write_error("ERROR: max 8 plot series reached\n");
        return;
    }
    if (ys->type == TYPE_VOLUME3D || ys->type == TYPE_VOLUME4D) {
        vbl_bridge_write_error("ERROR: plot-line expects 1D data. Use (tmean ...), (voxel ...), or (slice ...) first.\n");
        return;
    }
    int count = ys->nt > 1 ? ys->nt : ys->nx * ys->ny * ys->nz;
    if (count < 1) {
        vbl_bridge_write_error("ERROR: empty data\n");
        return;
    }
    if (count > MAX_PLOT_POINTS) {
        count = MAX_PLOT_POINTS;
        vbl_bridge_write_error("WARN: data truncated to 512 points\n");
    }
    int x_count = xs ? (xs->nt > 1 ? xs->nt : xs->nx * xs->ny * xs->nz) : count;
    app->plot_series[series_index].count = count;
    app->plot_series[series_index].color = plot_palette[series_index % 8];
    snprintf(app->plot_series[series_index].name,
             sizeof(app->plot_series[series_index].name), "%s", name ? name : "series");
    int64_t y_stride = ys->nt > 1 ? (int64_t)ys->nx * ys->ny * ys->nz : 1;
    int64_t x_stride = xs && xs->nt > 1 ? (int64_t)xs->nx * xs->ny * xs->nz : 1;
    if (y_stride < 1) y_stride = 1;
    if (x_stride < 1) x_stride = 1;
    for (int i = 0; i < count; i++) {
        app->plot_series[series_index].ys[i] = ys->data[i * y_stride];
        app->plot_series[series_index].xs[i] = xs ? xs->data[(i % x_count) * x_stride] : (float)i;
    }
    app->plot_series_count++;
}

static Value *bridge_op_plot_line(int argc, Value **args) {
    App *app = vbl_bridge_app();
    if (!app || argc < 1) return val_new_nil();
    app->plot_series_count = 0;
    app->plot_hist_count = 0;
    plot_add_series(app, args[0], argc >= 2 ? args[1] : NULL, NULL);
    app->repl_mode = 1;
    return val_new_nil();
}

static Value *bridge_op_add_line(int argc, Value **args) {
    App *app = vbl_bridge_app();
    if (!app || argc < 1) return val_new_nil();
    Value *ys = args[0];
    if (!ys || !ys->data || ys->type == TYPE_NIL) {
        vbl_bridge_write_error("ERROR: add-line needs valid data\n");
        return val_new_nil();
    }
    char name[32];
    snprintf(name, sizeof(name), "S%d", app->plot_series_count + 1);
    plot_add_series(app, ys, argc >= 2 ? args[1] : NULL, name);
    app->repl_mode = 1;
    return val_new_nil();
}

static Value *bridge_op_plot_hist(int argc, Value **args) {
    App *app = vbl_bridge_app();
    if (!app || argc < 1) return val_new_nil();
    Value *value = args[0];
    int bins = argc >= 2 ? (int)(args[1]->data[0] + 0.5f) : 16;
    if (bins < 2) bins = 2;
    if (bins > 64) bins = 64;
    int count = value->nt > 1 ? value->nt : value->nx * value->ny * value->nz;
    if (count < 1) {
        vbl_bridge_write_error("ERROR: empty data\n");
        return val_new_nil();
    }
    float low = value->data[0], high = value->data[0];
    for (int i = 0; i < count; i++) {
        if (value->data[i] < low) low = value->data[i];
        if (value->data[i] > high) high = value->data[i];
    }
    float range = high - low;
    if (range < 0.0001f) range = 1.0f;
    app->plot_hist_count = bins;
    app->plot_hist_min = low; app->plot_hist_max = high;
    app->plot_series_count = 0;
    memset(app->plot_hist, 0, sizeof(app->plot_hist));
    for (int i = 0; i < count; i++) {
        int bin = (int)((value->data[i] - low) / range * (float)bins);
        if (bin < 0) bin = 0;
        if (bin >= bins) bin = bins - 1;
        app->plot_hist[bin]++;
    }
    snprintf(app->plot_xlabel, sizeof(app->plot_xlabel), "%s", "value");
    snprintf(app->plot_ylabel, sizeof(app->plot_ylabel), "%s", "count");
    app->repl_mode = 1;
    return val_new_nil();
}

static Value *bridge_op_clear(int argc, Value **args) {
    (void)argc; (void)args;
    App *app = vbl_bridge_app();
    if (!app) return val_new_nil();
    app->repl_out_count = 0; app->repl_scroll = 0; app->repl_mode = 0;
    app->plot_series_count = 0; app->plot_hist_count = 0;
    app->plot_xlabel[0] = '\0'; app->plot_ylabel[0] = '\0';
    return val_new_nil();
}

static Value *bridge_op_drift(int argc, Value **args) {
    App *app = vbl_bridge_app();
    if (!app || argc < 1) return val_new_nil();
    if (args[0]->type != TYPE_VOLUME3D || args[0]->nx != 1 ||
        args[0]->ny != 1 || args[0]->nz != 1) {
        vbl_bridge_write_error("ERROR: (drift n [stride]) expects integer slot index\n");
        return val_new_nil();
    }
    int index = (int)(args[0]->data[0] + 0.5f);
    if (index < 0 || index >= app->num_slots) {
        vbl_bridge_write_error("ERROR: drift slot index out of range\n");
        return val_new_nil();
    }
    ImageSlot *slot = &app->slots[index];
    if (!slot->vol || slot->nt < 2) {
        vbl_bridge_write_error("ERROR: drift needs 4D slot with >= 2 timepoints\n");
        return val_new_nil();
    }
    if (slot->loaded_t_count < slot->nt) {
        vbl_bridge_write_error("ERROR: drift needs the full 4D slot; background load is still running\n");
        return val_new_nil();
    }
    int factor = argc >= 2 && args[1]->type == TYPE_VOLUME3D &&
                 args[1]->nx == 1 && args[1]->ny == 1 && args[1]->nz == 1
                 ? (int)(args[1]->data[0] + 0.5f) : 1;
    if (factor < 1) factor = 1;
    int64_t frame_size = (int64_t)slot->nx * slot->ny * slot->nz;
    Value *result = val_new_timeseries(slot->nt, slot->tr);
    float *frame_zero = malloc((size_t)frame_size * sizeof(float));
    for (int64_t i = 0; i < frame_size; i++) frame_zero[i] = slot->vol[i];
    for (int timepoint = 0; timepoint < slot->nt; timepoint++) {
        double sum = 0.0;
        int64_t sample_count = 0;
        for (int64_t i = 0; i < frame_size; i += factor) {
            if (fabsf(frame_zero[i]) < 1e-6f) continue;
            sum += fabsf(slot->vol[timepoint * frame_size + i] - frame_zero[i]);
            sample_count++;
        }
        result->data[timepoint] = sample_count > 0 ? (float)(sum / sample_count) : 0.0f;
    }
    free(frame_zero);
    snprintf(result->label, sizeof(result->label), "(drift slot %d)", index);
    return result;
}

static GraphNode *make_call_node(OpDef *operation, AstNode *ast, int max_args) {
    GraphNode *node = calloc(1, sizeof(GraphNode));
    node->type = GN_CALL;
    node->op = operation;
    int count = ast->list.count - 1;
    if (count > max_args) count = max_args;
    if (count > 0) node->args = malloc((size_t)count * sizeof(*node->args));
    for (int i = 0; i < count; i++) node->args[i] = graph_build(ast->list.items[i + 1]);
    node->arg_count = count;
    return node;
}

GraphNode *vbl_bridge_graph_hook(const char *op_name, AstNode *ast) {
    static OpDef slot = {"slot", bridge_op_slot, 1, 2};
    static OpDef show = {"show", bridge_op_show, 1, 1};
    static OpDef plot_line = {"plot-line", bridge_op_plot_line, 1, 2};
    static OpDef add_line = {"add-line", bridge_op_add_line, 1, 2};
    static OpDef plot_hist = {"plot-hist", bridge_op_plot_hist, 1, 2};
    static OpDef clear = {"clear", bridge_op_clear, 0, 0};
    static OpDef drift = {"drift", bridge_op_drift, 1, 2};

    if (strcmp(op_name, "slot") == 0) return make_call_node(&slot, ast, 2);
    if (strcmp(op_name, "show") == 0 && ast->list.count >= 2)
        return make_call_node(&show, ast, 1);
    if (strcmp(op_name, "plot-line") == 0 && ast->list.count >= 2)
        return make_call_node(&plot_line, ast, 2);
    if (strcmp(op_name, "add-line") == 0 && ast->list.count >= 2)
        return make_call_node(&add_line, ast, 2);
    if (strcmp(op_name, "plot-hist") == 0 && ast->list.count >= 2)
        return make_call_node(&plot_hist, ast, 2);
    if (strcmp(op_name, "clear") == 0) return make_call_node(&clear, ast, 0);
    if (strcmp(op_name, "drift") == 0 && ast->list.count >= 2) {
        AstNode *argument = ast->list.items[1];
        if (argument->type == AST_LIST && argument->list.count >= 2 &&
            argument->list.items[0]->type == AST_SYMBOL &&
            strcmp(argument->list.items[0]->symbol, "slot") == 0) {
            GraphNode *node = calloc(1, sizeof(GraphNode));
            node->type = GN_CALL; node->op = &drift;
            node->args = malloc(sizeof(*node->args));
            node->args[0] = graph_build(argument->list.items[1]);
            node->arg_count = 1;
            if (ast->list.count >= 3) {
                node->args = realloc(node->args, 2 * sizeof(*node->args));
                node->args[1] = graph_build(ast->list.items[2]);
                node->arg_count = 2;
            }
            return node;
        }
    }
    return NULL;
}

GraphNode *vbl_bridge_make_show_node(GraphNode *subexpression) {
    static OpDef show = {"show", bridge_op_show, 1, 1};
    GraphNode *node = calloc(1, sizeof(GraphNode));
    node->type = GN_CALL; node->op = &show;
    node->args = malloc(sizeof(*node->args));
    node->args[0] = subexpression;
    node->arg_count = 1;
    return node;
}
