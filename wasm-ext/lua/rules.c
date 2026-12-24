#include <limits.h>
#include <stddef.h>
#include <stdint.h>
#include <stdlib.h>

#include "lauxlib.h"
#include "lua.h"
#include "lualib.h"

#define IMPORT(name) __attribute__((import_module("vera:sim@1.0"), import_name(name)))
IMPORT("frame") uint32_t game_frame(void);
IMPORT("log") void game_log(const char *, size_t);
IMPORT("random") int game_random(int32_t, int32_t, int32_t *);
IMPORT("lookup") int game_lookup(int32_t, const char *, size_t, int32_t *);
IMPORT("get") int game_get(int64_t, int32_t, int64_t *);
IMPORT("set") int game_set(int64_t, int32_t, int64_t);
IMPORT("var_get") int game_var_get(int64_t, int32_t, int64_t *);
IMPORT("var_set") int game_var_set(int64_t, int32_t, int64_t);

/* Matches wasm-ext/src/lib.rs ActionParams. */
typedef struct {
    int32_t id, arg, arg2;
    int64_t value, value2, cell, house, other;
    const char *text;
    int32_t text_len;
    int32_t extra, extra_len;
} ActionParams;
_Static_assert(sizeof(ActionParams) == 72, "VERA ActionParams layout");
_Static_assert(offsetof(ActionParams, text) == 56, "VERA ActionParams text");
IMPORT("action") int game_action(int32_t, int64_t, const ActionParams *, size_t, int64_t *);

/* libc can reference stream functions even for its in-memory formatting
 * paths. Resolve those references in the guest. No WASI imports are provided
 * by the game, and a Lua script cannot open a file or use a host descriptor. */
enum { WASI_BADF = 8 };
int __imported_wasi_snapshot_preview1_fd_close(int fd) { return WASI_BADF; }
int __imported_wasi_snapshot_preview1_fd_prestat_get(int fd, void *out) { return WASI_BADF; }
int __imported_wasi_snapshot_preview1_fd_prestat_dir_name(int fd, char *path, size_t length) { return WASI_BADF; }
int __imported_wasi_snapshot_preview1_fd_read(int fd, const void *vec, size_t count, size_t *read) { return WASI_BADF; }
int __imported_wasi_snapshot_preview1_fd_seek(int fd, int64_t offset, int whence, uint64_t *out) { return WASI_BADF; }
int __imported_wasi_snapshot_preview1_fd_write(int fd, const void *vec, size_t count, size_t *written) { return WASI_BADF; }
_Noreturn void __imported_wasi_snapshot_preview1_proc_exit(int status) { __builtin_trap(); }

/* The game replaces this region of the module's initial data with the Lua
 * source. Length is volatile because the linked template starts empty. */
enum { MAX_SOURCE = 65536 };
static const struct {
    char marker[24];
    volatile uint32_t length;
    char source[MAX_SOURCE];
} script = {
    .marker = "VERA20K_LUA_SOURCE_V1!!",
    .length = 0,
    .source = { [0 ... MAX_SOURCE - 1] = '\x5a' },
};

static lua_State *state;

_Noreturn void vera_lua_fault(lua_State *L, int status) {
    if (status != LUA_ERRMEM && lua_type(L, -1) == LUA_TSTRING) {
        size_t length;
        const char *message = lua_tolstring(L, -1, &length);
        game_log(message, length > 240 ? 240 : length);
    } else {
        static const char message[] = "rules.lua stopped with a Lua error";
        game_log(message, sizeof(message) - 1);
    }
    __builtin_trap();
}

#include "bindings.h"
#include "api.inc"

static void *allocate(void *unused, void *ptr, size_t old_size, size_t size) {
    (void)unused;
    (void)old_size;
    if (size != 0) return realloc(ptr, size);
    free(ptr);
    return NULL;
}

static void open_library(const char *name, lua_CFunction open) {
    luaL_requiref(state, name, open, 1);
    lua_pop(state, 1);
}

__attribute__((export_name("vera_init")))
void init(void) {
    uint32_t length = script.length;
    if (length == 0 || length > MAX_SOURCE) __builtin_trap();
    state = lua_newstate(allocate, NULL);
    if (state == NULL) __builtin_trap();
    open_library(LUA_GNAME, luaopen_base);
    open_library(LUA_TABLIBNAME, luaopen_table);
    open_library(LUA_STRLIBNAME, luaopen_string);
    open_library(LUA_UTF8LIBNAME, luaopen_utf8);
    install_api(state);
    int status = luaL_loadbufferx(state, api_source, sizeof(api_source)-1, "@api.lua", "t");
    if (status != LUA_OK) vera_lua_fault(state, status);
    lua_call(state, 0, 2);
    lua_setfield(state, LUA_REGISTRYINDEX, "oreo_dispatch");
    lua_setfield(state, LUA_REGISTRYINDEX, "oreo_areas");
    status = luaL_loadbufferx(state, script.source, length, "@rules.lua", "t");
    if (status != LUA_OK) vera_lua_fault(state, status);
    lua_call(state, 0, 0);
}

static void callback(const char *name) {
    int type = lua_getglobal(state, name);
    if (type == LUA_TNIL) {
        lua_pop(state, 1);
        return;
    }
    lua_pushinteger(state, game_frame());
    lua_call(state, 1, 0);
}

__attribute__((export_name("on_scenario_start")))
void on_start(void) { callback("on_start"); }

__attribute__((export_name("on_frame")))
void on_frame(void) {
    lua_getfield(state, LUA_REGISTRYINDEX, "oreo_areas");
    lua_pushinteger(state, game_frame());
    lua_call(state, 1, 0);
    callback("on_frame");
}
