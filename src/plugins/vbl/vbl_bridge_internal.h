/* Internal coordination between the VBL runtime and VoxelBase operations. */
#ifndef VBL_BRIDGE_INTERNAL_H
#define VBL_BRIDGE_INTERNAL_H

#include "app.h"
#include "worker/graph.h"
#include "worker/parser.h"

App *vbl_bridge_app(void);
void vbl_bridge_set_app(App *app);
void vbl_bridge_write_error(const char *message);
void vbl_bridge_clear_error(void);
int vbl_bridge_has_error(void);
const char *vbl_bridge_error(void);
void vbl_bridge_reset_environment(void);
int vbl_bridge_evaluate_input(const char *input);

GraphNode *vbl_bridge_graph_hook(const char *op_name, AstNode *ast);
GraphNode *vbl_bridge_make_show_node(GraphNode *subexpression);

#endif
