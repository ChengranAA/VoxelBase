/*
 *  BareMRI — MCP Server Plugin
 *
 *  Model Context Protocol server over TCP (local only).
 *  Listens on an ephemeral port, broadcasts MCP_PORT=<port> on startup.
 */

#include "core/app.h"
#include "core/plugin.h"
#include "mcp_internal.h"

#include <errno.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#ifdef _WIN32
  #include <winsock2.h>
  #pragma comment(lib, "ws2_32.lib")
  #define socklen_t int
  #define SHUT_RDWR SD_BOTH
#else
  #include <unistd.h>
  #include <sys/socket.h>
  #include <netinet/in.h>
  #include <fcntl.h>
  #define closesocket close
#endif

static int mcp_set_nonblock(int fd) {
#ifdef _WIN32
    unsigned long mode = 1;
    return ioctlsocket(fd, FIONBIO, &mode);
#else
    int flags = fcntl(fd, F_GETFL, 0);
    if (flags < 0) return -1;
    return fcntl(fd, F_SETFL, flags | O_NONBLOCK);
#endif
}

/* MCP command parsing and responses are implemented in mcp_commands.c. */

/* ── Forward declare the plugin descriptor (used by hooks for ctx) ── */
extern Plugin mcp_plugin;

/* ── Plugin lifecycle hooks ──────────────────────────────────────── */

static int mcp_plugin_init(struct App *a) {
    (void)a;
    MCPState *s = calloc(1, sizeof(MCPState));
    if (!s) return 0;

#ifdef _WIN32
    WSADATA wsa;
    if (WSAStartup(MAKEWORD(2, 2), &wsa)) { free(s); return 0; }
#endif

    s->listen_fd = (int)socket(AF_INET, SOCK_STREAM, 0);
    if (s->listen_fd < 0) {
        fprintf(stderr, "MCP: socket() failed\n");
#ifdef _WIN32
        WSACleanup();
#endif
        free(s);
        return 0;
    }

    /* allow immediate rebind after crash */
    {
        int one = 1;
        setsockopt(s->listen_fd, SOL_SOCKET, SO_REUSEADDR,
                   (const char*)&one, sizeof(one));
    }

    struct sockaddr_in addr;
    memset(&addr, 0, sizeof(addr));
    addr.sin_family = AF_INET;
    addr.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
    addr.sin_port = 0; /* ephemeral */

    if (bind(s->listen_fd, (struct sockaddr*)&addr, sizeof(addr)) < 0) {
        fprintf(stderr, "MCP: bind() failed\n");
        closesocket(s->listen_fd);
#ifdef _WIN32
        WSACleanup();
#endif
        free(s);
        return 0;
    }

    /* read back assigned port */
    {
        struct sockaddr_in bound;
        socklen_t blen = sizeof(bound);
        if (getsockname(s->listen_fd, (struct sockaddr*)&bound, &blen) == 0) {
            int port = ntohs(bound.sin_port);
            printf("MCP_PORT=%d\n", port);
            fflush(stdout);
        }
    }

    if (listen(s->listen_fd, 1) < 0) {
        fprintf(stderr, "MCP: listen() failed\n");
        closesocket(s->listen_fd);
#ifdef _WIN32
        WSACleanup();
#endif
        free(s);
        return 0;
    }

    mcp_set_nonblock(s->listen_fd);
    s->conn_fd = -1;
    s->rlen = 0;
    s->wpos = 0;
    s->wsent = 0;

    mcp_plugin.ctx = s;

    fprintf(stderr, "MCP: listening on localhost (port echoed to stdout)\n");
    return 0;
}

static int mcp_plugin_frame(struct App *a) {
    MCPState *s = (MCPState *)mcp_plugin.ctx;
    if (!s) return 0;

    /* ---- accept ---- */
    if (s->conn_fd < 0 && s->listen_fd >= 0) {
        int fd = (int)accept(s->listen_fd, NULL, NULL);
        if (fd >= 0) {
            if (mcp_set_nonblock(fd) < 0) {
                closesocket(fd);
            } else {
                s->conn_fd = fd;
                s->rlen = 0;
                s->wpos = 0;
                s->wsent = 0;
            }
        } else if (fd < 0) {
#ifdef _WIN32
            if (WSAGetLastError() != WSAEWOULDBLOCK)
#else
            if (errno != EAGAIN && errno != EWOULDBLOCK)
#endif
                fprintf(stderr, "MCP: accept() error\n");
        }
    }

    if (s->conn_fd < 0) return 0;

    /* ---- read ---- */
    if (s->rlen < MCP_BUF_SIZE - 1) {
        int n = (int)recv(s->conn_fd,
                          s->rbuf + s->rlen,
                          MCP_BUF_SIZE - 1 - s->rlen, 0);
        if (n > 0) {
            s->rlen += n;
            s->rbuf[s->rlen] = '\0';
        } else if (n == 0 || (n < 0
#ifndef _WIN32
                   && errno != EAGAIN && errno != EWOULDBLOCK
#endif
#ifdef _WIN32
                   && WSAGetLastError() != WSAEWOULDBLOCK
#endif
                   )) {
            /* connection closed or error */
            closesocket(s->conn_fd);
            s->conn_fd = -1;
            s->rlen = 0;
            return 0;
        }
    }

    /* ---- dispatch ---- */
    /* Look for a complete line (terminated by \n) */
    while (s->rlen > 0) {
        char *nl = (char*)memchr(s->rbuf, '\n', s->rlen);
        if (!nl) break;
        *nl = '\0';
        int line_len = (int)(nl - s->rbuf);

        /* parse and dispatch */
        if (s->wsent >= s->wpos && line_len > 0 && s->rbuf[0] == '{') {
            mcp_dispatch(a, s, s->rbuf, line_len);
        }

        /* remove the processed line from the buffer */
        int consumed = line_len + 1;
        memmove(s->rbuf, s->rbuf + consumed,
                s->rlen - consumed);
        s->rlen -= consumed;
    }

    /* buffer full but no complete line — protocol violation */
    if (s->rlen >= MCP_BUF_SIZE - 1) {
        fprintf(stderr, "MCP: client sent oversized line, disconnecting\n");
        closesocket(s->conn_fd);
        s->conn_fd = -1;
        s->rlen = 0;
    }

    /* ---- write ---- */
    if (s->wsent < s->wpos) {
        int n = (int)send(s->conn_fd,
                          s->wbuf + s->wsent,
                          s->wpos - s->wsent, 0);
        if (n > 0) {
            s->wsent += n;
        } else if (n < 0
#ifndef _WIN32
                   && errno != EAGAIN && errno != EWOULDBLOCK
#endif
#ifdef _WIN32
                   && WSAGetLastError() != WSAEWOULDBLOCK
#endif
                   ) {
            closesocket(s->conn_fd);
            s->conn_fd = -1;
            s->rlen = 0;
            s->wpos = 0;
            s->wsent = 0;
        }
    }

    /* ---- reset write buffer when done ---- */
    if (s->wsent >= s->wpos) {
        s->wpos = 0;
        s->wsent = 0;
    }
    return 0;
}

static void mcp_plugin_shutdown(struct App *a) {
    (void)a;
    MCPState *s = (MCPState *)mcp_plugin.ctx;
    if (!s) return;

    if (s->conn_fd >= 0) {
        closesocket(s->conn_fd);
        s->conn_fd = -1;
    }
    if (s->listen_fd >= 0) {
        closesocket(s->listen_fd);
        s->listen_fd = -1;
    }
#ifdef _WIN32
    WSACleanup();
#endif

    free(s);
    mcp_plugin.ctx = NULL;
}

/* ── Plugin descriptor ────────────────────────────────────────────── */

Plugin mcp_plugin = {
    .name = "mcp",
    .ctx = NULL,
    .init = mcp_plugin_init,
    .frame = mcp_plugin_frame,
    .shutdown = mcp_plugin_shutdown,
};
