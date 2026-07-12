#ifndef VOXELBASE_MCP_INTERNAL_H
#define VOXELBASE_MCP_INTERNAL_H

#include "core/app.h"

#define MCP_BUF_SIZE 4096

/* Private state shared only by the transport and command modules. */
typedef struct {
    int listen_fd;
    int conn_fd;
    char rbuf[MCP_BUF_SIZE];
    int rlen;
    char wbuf[MCP_BUF_SIZE];
    int wpos;
    int wsent;
} MCPState;

/* Parse one complete newline-delimited JSON request and queue its response. */
void mcp_dispatch(App *app, MCPState *state, const char *json, int len);

#endif
