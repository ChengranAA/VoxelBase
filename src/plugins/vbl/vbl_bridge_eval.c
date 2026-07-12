/* VBL REPL parsing, special forms, output rendering, and stderr capture. */
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#include "vbl_bridge_internal.h"
#include "worker/env.h"
#include "worker/graph.h"
#include "worker/ops.h"
#include "worker/parser.h"
#include "worker/types.h"

typedef struct {
    const char *name;
    const char *signature;
    const char *description;
    const char *tags;
} OpInfo;

static const OpInfo k_ops[] = {
    {"+", "(+ a b)", "element-wise add, same-shape vols", "vol3d vol4d"},
    {"-", "(- a b)", "element-wise subtract", "vol3d vol4d"},
    {"*", "(* a b)", "element-wise multiply", "vol3d vol4d"},
    {"/", "(/ a b)", "element-wise divide", "vol3d vol4d"},
    {"bc+", "(bc+ vol scalar)", "broadcast add scalar to every voxel", "vol3d vol4d scalar"},
    {"bc-", "(bc- vol scalar)", "broadcast subtract", "vol3d vol4d scalar"},
    {"bc*", "(bc* vol scalar)", "broadcast multiply", "vol3d vol4d scalar"},
    {"bc/", "(bc/ vol scalar)", "broadcast divide", "vol3d vol4d scalar"},
    {"mean", "(mean vol)", "global scalar (3D) or temporal mean (4D)", "vol3d vol4d →scalar →vol3d"},
    {"tmean", "(tmean vol4d t0 t1)", "temporal mean over [t0, t1]", "vol4d →vol3d"},
    {"stdev", "(stdev vol)", "global stdev (3D) or temporal stdev (4D)", "vol3d vol4d →scalar →vol3d"},
    {"min", "(min vol)", "global min (3D) or temporal min (4D)", "vol3d vol4d →scalar →vol3d"},
    {"max", "(max vol)", "global max (3D) or temporal max (4D)", "vol3d vol4d →scalar →vol3d"},
    {"sum", "(sum vol)", "global sum (3D) or temporal sum (4D)", "vol3d vol4d →scalar →vol3d"},
    {"tstd", "(tstd vol4d)", "temporal stdev → vol3d", "vol4d →vol3d"},
    {"smooth", "(smooth vol fwhm)", "Gaussian smooth, fwhm in voxels/TRs", "vol3d vol4d timeseries"},
    {"crop", "(crop v x0 x1 y0 y1 z0 z1)", "crop to bounding box", "vol3d vol4d"},
    {"pad", "(pad v nx ny nz px py pz)", "pad to size with margin", "vol3d vol4d"},
    {"threshold", "(threshold vol val)", "binary mask: 1 where >val else 0", "vol3d →mask"},
    {"mask", "(mask vol thresh)", "float mask, voxels > thresh kept", "vol3d →mask"},
    {"mask-int", "(mask-int vol th dflt)", "integer label mask", "vol3d →mask"},
    {"correlate", "(correlate vol4d seed)", "Pearson r with seed timeseries", "vol4d timeseries →corrmap"},
    {"seed", "(seed vol4d x y z)", "extract timeseries at voxel", "vol4d →timeseries"},
    {"bandpass", "(bandpass vol4d lo hi)", "temporal bandpass filter", "vol4d timeseries"},
    {"detrend", "(detrend vol4d)", "linear detrend per voxel/ts", "vol4d timeseries"},
    {"drift", "(drift vol4d [stride])", "cumulative intensity drift displacement → timeseries", "vol4d"},
    {"noise", "(noise nx ny nz sig)", "Gaussian noise volume", "→vol3d scalar"},
    {"vol3d", "(vol3d nx ny nz [val])", "constant 3D volume", "→vol3d scalar"},
    {"vol4d", "(vol4d nx ny nz nt [val])", "constant 4D volume", "→vol4d scalar"},
    {"slice", "(slice vol axis coord)", "2D slice view (axis 0/1/2)", "vol3d vol4d →vol3d"},
    {"tslice", "(tslice vol4d t)", "3D volume at timepoint t", "vol4d →vol3d"},
    {"ts-range", "(ts-range ts t0 t1)", "extract timeseries sub-range", "timeseries"},
    {"copy", "(copy vol)", "independent deep copy", "vol3d vol4d mask corrmap"},
    {"voxel", "(voxel vol x y z [t])", "scalar at voxel coords", "vol3d vol4d →scalar"},
    {"eq", "(eq a b)", "element-wise equality mask", "vol3d vol4d →mask"},
    {"gt", "(gt a b)", "element-wise greater-than mask", "vol3d vol4d →mask"},
    {"lt", "(lt a b)", "element-wise less-than mask", "vol3d vol4d →mask"},
    {"and", "(and a b)", "element-wise logical AND", "mask"},
    {"or", "(or a b)", "element-wise logical OR", "mask"},
    {"affine", "(affine)", "identity 4×4 affine matrix", "→affine"},
    {"translate", "(translate dx dy dz)", "translation matrix", "→affine scalar"},
    {"rotate", "(rotate deg axis)", "rotation matrix", "→affine scalar"},
    {"scale", "(scale sx sy sz)", "scaling matrix", "→affine scalar"},
    {"apply", "(apply affine vol)", "transform volume by matrix", "affine vol3d vol4d"},
    {"slot", "(slot n [t])", "copy VoxelBase slot n as VBL Value", "→vol3d →vol4d scalar"},
    {"show", "(show val)", "push VBL Value as new VoxelBase slot", "vol3d vol4d"},
    {"plot-line", "(plot-line ys [xs])", "line+scatter plot in canvas", "scalar timeseries"},
    {"add-line", "(add-line ys [xs])", "add series to existing plot", "scalar timeseries"},
    {"plot-hist", "(plot-hist data [n])", "histogram with n bins", "scalar vol3d"},
    {"def", "(def name expr)", "bind Value to name", "any"},
    {"print", "(print expr)", "inspect Value", "any"},
    {"save", "(save val \"path\")", "save Value as .nii", "vol3d vol4d mask"},
    {"load", "(load \"path.nii\")", "load .nii into VBL Value", "→vol3d →vol4d"},
    {"load-script", "(load-script \"path.vbl\")", "run a .vbl script file", "any"},
    {"clear", "(clear)", "clear output + plots", "any"},
    {"repl-reset", "(repl-reset)", "reinitialize VBL environment", "any"},
    {"if", "(if cond then [else])", "conditional: eval then if truthy, else otherwise", "any"},
    {"vars", "(vars)", "list all defined variables", "any"},
};

static void append_output(App *app, const char *format, ...) {
    if (!app || app->repl_out_count >= 200) return;
    va_list arguments;
    va_start(arguments, format);
    vsnprintf(app->repl_output[app->repl_out_count++], 128, format, arguments);
    va_end(arguments);
}

static GraphNode *build_bridge_graph(AstNode *ast) { return graph_build(ast); }

static char *capture_value(Value *value) {
    int pipefd[2];
    if (pipe(pipefd) != 0) return NULL;
    int saved_stdout = dup(STDOUT_FILENO);
    if (saved_stdout < 0) {
        close(pipefd[0]); close(pipefd[1]);
        return NULL;
    }
    dup2(pipefd[1], STDOUT_FILENO);
    close(pipefd[1]);
    val_print(value);
    fflush(stdout);
    dup2(saved_stdout, STDOUT_FILENO);
    close(saved_stdout);

    char buffer[512];
    ssize_t length = read(pipefd[0], buffer, sizeof(buffer) - 1);
    close(pipefd[0]);
    if (length <= 0) return NULL;
    buffer[length] = '\0';
    if (buffer[length - 1] == '\n') buffer[length - 1] = '\0';
    return strdup(buffer);
}

static void output_value(App *app, Value *value, const char *prefix) {
    if (!value) return;
    char *output = capture_value(value);
    if (output) append_output(app, "%s%s", prefix, output);
    free(output);
}

static int is_reserved_name(const char *name) {
    static const char *reserved[] = {
        "def", "print", "show", "save", "vars", "exit", "help", "slot",
        "load", "load-script", "repl-reset", "clear", "plot-line", "add-line",
        "plot-hist", "if", NULL
    };
    for (int index = 0; reserved[index]; index++)
        if (strcmp(name, reserved[index]) == 0) return 1;
    return op_find(name) != NULL;
}

static const char *value_type_name(const Value *value) {
    if (!value) return "?";
    switch (value->type) {
        case TYPE_VOLUME3D: return "vol3d";
        case TYPE_VOLUME4D: return "vol4d";
        case TYPE_TIMESERIES: return "ts";
        case TYPE_CORRMAP: return "corrmap";
        case TYPE_MASK: return "mask";
        case TYPE_NIL: return "nil";
        case TYPE_AFFINE: return "affine";
    }
    return "?";
}

static void output_variables(App *app, int show_empty, int show_null) {
    int count = env_count();
    if (count == 0) {
        if (show_empty) append_output(app, "  (no variables defined)");
        return;
    }
    for (int index = 0; index < count; index++) {
        const char *name;
        Value *value;
        env_get(index, &name, &value);
        const char *type = value_type_name(value);
        if (value && value->type == TYPE_VOLUME3D &&
            value->nx == 1 && value->ny == 1 && value->nz == 1)
            append_output(app, "  %-20s %s = %.6g", name, type, value->data[0]);
        else if (value)
            append_output(app, "  %-20s %s %dx%dx%d", name, type,
                          value->nx, value->ny, value->nz);
        else if (show_null)
            append_output(app, "  %-20s (null)", name);
    }
}

static void output_help_entry(App *app, const char *name) {
    for (size_t index = 0; index < sizeof(k_ops) / sizeof(k_ops[0]); index++)
        if (strcmp(k_ops[index].name, name) == 0)
            append_output(app, "  %-12s %s", k_ops[index].signature,
                          k_ops[index].description);
}

static void output_help(App *app, AstNode *ast) {
    if (ast->list.count >= 2 && ast->list.items[1] &&
        ast->list.items[1]->type == AST_SYMBOL) {
        const char *target = ast->list.items[1]->symbol;
        int shown = 0;
        for (size_t index = 0; index < sizeof(k_ops) / sizeof(k_ops[0]); index++) {
            if (!strstr(k_ops[index].tags, target)) continue;
            if (!shown) append_output(app, "  ── ops for: %s ──", target);
            append_output(app, "  %-12s %s", k_ops[index].signature,
                          k_ops[index].description);
            shown++;
        }
        if (!shown) {
            for (size_t index = 0; index < sizeof(k_ops) / sizeof(k_ops[0]); index++) {
                if (strcmp(k_ops[index].name, target) != 0) continue;
                append_output(app, "  %s  %s", k_ops[index].signature,
                              k_ops[index].description);
                shown = 1;
                break;
            }
        }
        if (!shown) append_output(app, "  ? unknown: %s  — try (help) for full list", target);
        return;
    }

    static const char *special[] = {"def", "print", "save", "load", "load-script", "slot", "show", "if", "vars", "clear", "repl-reset", NULL};
    static const char *arithmetic[] = {"+", "-", "*", "/", "bc+", "bc-", "bc*", "bc/", NULL};
    static const char *stats[] = {"mean", "tmean", "stdev", "min", "max", "sum", "tstd", NULL};
    static const char *spatial[] = {"smooth", "crop", "pad", "threshold", "mask", "mask-int", "correlate", "seed", "bandpass", "detrend", "drift", "noise", NULL};
    static const char *views[] = {"vol3d", "vol4d", "slice", "tslice", "ts-range", "copy", "voxel", "eq", "gt", "lt", "and", "or", "affine", "translate", "rotate", "scale", "apply", "plot-line", "add-line", "plot-hist", NULL};
    const struct { const char *title; const char *const *entries; } groups[] = {
        {"  ── Special Forms ──", special}, {"  ── Arithmetic ──", arithmetic},
        {"  ── Stats ──", stats}, {"  ── Spatial + Signal ──", spatial},
        {"  ── Views + Compare + Affine + Plot ──", views},
    };
    for (size_t group = 0; group < sizeof(groups) / sizeof(groups[0]); group++) {
        append_output(app, "%s", groups[group].title);
        for (int index = 0; groups[group].entries[index]; index++)
            output_help_entry(app, groups[group].entries[index]);
    }
}

static int evaluate_ast(App *app, AstNode *ast);
static int evaluate_if(App *app, AstNode *ast, const char *output_prefix);
static int evaluate_def(App *app, AstNode *ast);

static int evaluate_graph_and_capture(App *app, AstNode *ast, const char *output_prefix,
                                      int suppress_nil) {
    GraphNode *graph = build_bridge_graph(ast);
    if (graph && graph_eval(graph) == 0 && graph->result &&
        (!suppress_nil || graph->result->type != TYPE_NIL))
        output_value(app, graph->result, output_prefix);
    graph_free(graph);
    return 0;
}

static int evaluate_script_ast(App *app, AstNode *ast) {
    if (ast->type == AST_LIST && ast->list.count > 0 &&
        ast->list.items[0]->type == AST_SYMBOL) {
        const char *command = ast->list.items[0]->symbol;
        if (strcmp(command, "def") == 0 && ast->list.count >= 3 &&
            ast->list.items[1]->type == AST_SYMBOL)
            return evaluate_def(app, ast);
        if (strcmp(command, "vars") == 0) {
            output_variables(app, 0, 0);
            return 0;
        }
        if (strcmp(command, "if") == 0 && ast->list.count >= 3)
            return evaluate_if(app, ast, "  ");
        return evaluate_graph_and_capture(app, ast, "  ", 0);
    }
    return 0;
}

static void run_script(App *app, const char *path) {
    FILE *script = fopen(path, "r");
    if (!script) {
        append_output(app, "  cannot open: %s", path);
        return;
    }
    char line[4096];
    int line_number = 0;
    while (fgets(line, sizeof(line), script)) {
        line_number++;
        char *input = line;
        while (*input == ' ' || *input == '\t') input++;
        if (*input == '\0' || *input == '\n' || *input == ';') continue;
        size_t length = strlen(input);
        while (length && (input[length - 1] == '\n' || input[length - 1] == '\r'))
            input[--length] = '\0';
        AstNode *ast = parse_expr(input);
        if (!ast) {
            append_output(app, "  [line %d] parse error", line_number);
            continue;
        }
        if (ast->type == AST_LIST && ast->list.count >= 3 &&
            ast->list.items[0]->type == AST_SYMBOL &&
            strcmp(ast->list.items[0]->symbol, "def") == 0 &&
            ast->list.items[1]->type == AST_SYMBOL &&
            is_reserved_name(ast->list.items[1]->symbol)) {
            append_output(app, "  [line %d] ERROR: '%s' is reserved", line_number,
                          ast->list.items[1]->symbol);
            ast_free(ast);
            continue;
        }
        evaluate_script_ast(app, ast);
        ast_free(ast);
    }
    fclose(script);
    append_output(app, "  [loaded: %s]", path);
}

static int evaluate_if(App *app, AstNode *ast, const char *output_prefix) {
    if (ast->list.count < 3) return 0;
    GraphNode *condition = build_bridge_graph(ast->list.items[1]);
    int truthy = 0;
    if (condition && graph_eval(condition) == 0 && condition->result) {
        Value *value = condition->result;
        truthy = value->is_int ? (value->idata && value->idata[0] != 0)
                                : (value->data && value->data[0] != 0.0f);
    }
    graph_free(condition);
    AstNode *branch = truthy ? ast->list.items[2]
        : (ast->list.count >= 4 ? ast->list.items[3] : NULL);
    if (!branch) return 0;
    return evaluate_graph_and_capture(app, branch, output_prefix, 0);
}

static int evaluate_def(App *app, AstNode *ast) {
    if (ast->list.count < 3 || ast->list.items[1]->type != AST_SYMBOL) return 0;
    const char *name = ast->list.items[1]->symbol;
    if (is_reserved_name(name)) {
        append_output(app, "  ERROR: '%s' is reserved", name);
        return -1;
    }
    GraphNode *graph = build_bridge_graph(ast->list.items[2]);
    if (graph && graph_eval(graph) == 0) {
        env_bind(name, graph->result);
        graph->result = NULL;
        graph->literal = NULL;
    }
    graph_free(graph);
    return 0;
}

static int evaluate_ast(App *app, AstNode *ast) {
    if (ast->type == AST_LIST && ast->list.count > 0 &&
        ast->list.items[0]->type == AST_SYMBOL) {
        const char *command = ast->list.items[0]->symbol;
        if (strcmp(command, "exit") == 0) return 0;
        if (strcmp(command, "repl-reset") == 0) {
            vbl_bridge_reset_environment();
            append_output(app, "  REPL reset. VBL env cleared.");
            return 0;
        }
        if (strcmp(command, "help") == 0) { output_help(app, ast); return 0; }
        if (strcmp(command, "def") == 0 && ast->list.count >= 3 &&
            ast->list.items[1]->type == AST_SYMBOL)
            return evaluate_def(app, ast);
        if (strcmp(command, "if") == 0 && ast->list.count >= 3)
            return evaluate_if(app, ast, "");
        if (strcmp(command, "print") == 0 && ast->list.count >= 2) {
            if (ast->list.items[1]->type == AST_STRING) {
                append_output(app, "  \"%s\"", ast->list.items[1]->string);
                return 0;
            }
            GraphNode *graph = build_bridge_graph(ast->list.items[1]);
            if (graph && graph_eval(graph) == 0 && graph->result)
                output_value(app, graph->result, "  ");
            graph_free(graph);
            return 0;
        }
        if (strcmp(command, "vars") == 0) { output_variables(app, 1, 1); return 0; }
        if (strcmp(command, "show") == 0 && ast->list.count >= 2) {
            GraphNode *graph = build_bridge_graph(ast->list.items[1]);
            GraphNode *show_graph = vbl_bridge_make_show_node(graph);
            if (show_graph && graph_eval(show_graph) == 0) {
                val_free(show_graph->result);
                show_graph->result = NULL;
            }
            graph_free(show_graph);
            return 0;
        }
        if (strcmp(command, "load-script") == 0 && ast->list.count >= 2 &&
            ast->list.items[1]->type == AST_STRING) {
            run_script(app, ast->list.items[1]->string);
            return 0;
        }
    }

    if (ast->type == AST_STRING) {
        append_output(app, "  \"%s\"", ast->string);
        return 0;
    }
    return evaluate_graph_and_capture(app, ast, "  ", 1);
}

static void restore_stderr(App *app, int saved_stderr, int read_end, int *result) {
    if (saved_stderr >= 0) {
        fflush(stderr);
        dup2(saved_stderr, STDERR_FILENO);
        close(saved_stderr);
    }
    if (saved_stderr >= 0 && read_end >= 0) {
        char buffer[1024];
        ssize_t length = read(read_end, buffer, sizeof(buffer) - 1);
        close(read_end);
        if (length > 0) {
            buffer[length] = '\0';
            while (length && (buffer[length - 1] == '\n' || buffer[length - 1] == '\r'))
                buffer[--length] = '\0';
            if (length) {
                if (vbl_bridge_has_error())
                    append_output(app, "  %s", vbl_bridge_error());
                append_output(app, "  ! %s", buffer);
                vbl_bridge_clear_error();
            }
        }
    }
    if (vbl_bridge_has_error()) {
        append_output(app, "  %s", vbl_bridge_error());
        vbl_bridge_clear_error();
        *result = -1;
    }
}

int vbl_bridge_evaluate_input(const char *input) {
    App *app = vbl_bridge_app();
    int result = 0;
    int error_pipe[2] = {-1, -1};
    int saved_stderr = -1;
    if (pipe(error_pipe) == 0) {
        saved_stderr = dup(STDERR_FILENO);
        if (saved_stderr >= 0) {
            dup2(error_pipe[1], STDERR_FILENO);
            close(error_pipe[1]);
            error_pipe[1] = -1;
        } else {
            close(error_pipe[0]); close(error_pipe[1]);
            error_pipe[0] = error_pipe[1] = -1;
        }
    }

    while (*input == ' ' || *input == '\t') input++;
    if (*input && *input != '\n') {
        if (*input == ';') append_output(app, "  %s", input);
        else {
            int depth = 0;
            for (const char *character = input; *character; character++) {
                if (*character == '(') depth++;
                else if (*character == ')') depth--;
            }
            if (depth != 0) {
                append_output(app, "  (unbalanced parentheses)");
                result = -1;
            } else {
                char *copy = strdup(input);
                AstNode *ast = parse_expr(copy);
                free(copy);
                if (!ast) {
                    append_output(app, "  parse error");
                    result = -1;
                } else {
                    result = evaluate_ast(app, ast);
                    ast_free(ast);
                }
            }
        }
    }
    restore_stderr(app, saved_stderr, error_pipe[0], &result);
    return result;
}
