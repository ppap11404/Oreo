static int32_t integer32(lua_State *L, int index) {
    lua_Integer value = luaL_checkinteger(L, index);
    luaL_argcheck(L, value >= INT32_MIN && value <= INT32_MAX, index, "expected a 32-bit integer");
    return (int32_t)value;
}

static int32_t name_id(lua_State *L, int32_t kind, int index) {
    size_t length;
    const char *name = luaL_checklstring(L, index, &length);
    int32_t id;
    if (game_lookup(kind, name, length, &id) != 0) {
        luaL_argerror(L, index, "unknown name in the game's rules");
    }
    return id;
}

static int value_and_status(lua_State *L, int64_t value, int status) {
    if (status == 0) lua_pushinteger(L, value);
    else lua_pushnil(L);
    lua_pushinteger(L, status);
    return 2;
}

static int frame(lua_State *L) {
    lua_pushinteger(L, game_frame());
    return 1;
}

static int log_line(lua_State *L) {
    size_t length;
    const char *line = luaL_checklstring(L, 1, &length);
    game_log(line, length);
    return 0;
}

static int random_integer(lua_State *L) {
    int32_t low = integer32(L, 1);
    int32_t high = integer32(L, 2);
    int32_t value = 0;
    int status = game_random(low, high, &value);
    return value_and_status(L, value, status);
}

static int get_property(lua_State *L) {
    int64_t target = luaL_checkinteger(L, 1);
    int32_t property = name_id(L, 19, 2);
    int64_t value = 0;
    int status = game_get(target, property, &value);
    return value_and_status(L, value, status);
}

static int set_property(lua_State *L) {
    int status = game_set(luaL_checkinteger(L, 1), name_id(L, 19, 2), luaL_checkinteger(L, 3));
    lua_pushinteger(L, status);
    return 1;
}

static int get_variable(lua_State *L) {
    int64_t value = 0;
    int status = game_var_get(luaL_checkinteger(L, 1), integer32(L, 2), &value);
    return value_and_status(L, value, status);
}

static int set_variable(lua_State *L) {
    int status = game_var_set(luaL_checkinteger(L, 1), integer32(L, 2), luaL_checkinteger(L, 3));
    lua_pushinteger(L, status);
    return 1;
}

static int64_t field(lua_State *L, const char *key, int64_t fallback, int check32) {
    lua_getfield(L, 3, key);
    int64_t value = fallback;
    if (!lua_isnil(L, -1)) value = check32 ? integer32(L, lua_gettop(L)) : luaL_checkinteger(L, -1);
    lua_pop(L, 1);
    return value;
}

static int action(lua_State *L) {
    int kind = name_id(L, 21, 1);
    int64_t target = luaL_optinteger(L, 2, 0);
    ActionParams params = { .id = -1 };
    if (!lua_isnoneornil(L, 3)) {
        luaL_checktype(L, 3, LUA_TTABLE);
        params.id = (int32_t)field(L, "id", -1, 1);
        params.arg = (int32_t)field(L, "arg", 0, 1);
        params.arg2 = (int32_t)field(L, "arg2", 0, 1);
        params.value = field(L, "value", 0, 0);
        params.value2 = field(L, "value2", 0, 0);
        params.cell = field(L, "cell", 0, 0);
        params.house = field(L, "house", 0, 0);
        params.other = field(L, "other", 0, 0);
        lua_getfield(L, 3, "text");
        if (!lua_isnil(L, -1)) {
            size_t length;
            params.text = luaL_checklstring(L, -1, &length);
            params.text_len = (int32_t)length;
        }
    }
    int64_t result = 0;
    int status = game_action(kind, target, &params, sizeof(params), &result);
    return value_and_status(L, result, status);
}

#include "model_frame.h"
#include "simulation.h"

static void install_api(lua_State *state) {
    static const luaL_Reg api[] = {
        {"_query",query}, {"_has",supported}, {"_on",subscribe}, {"_off",unsubscribe},
        {"try_lookup",try_lookup}, {"name_of",name_of}, {"get_many",get_many},
        {"modify",modify}, {"unmodify",unmodify},
        {"release_effect",release_effect}, {"model_frame",model_frame},{"draw_model_frame",draw_model_frame},
        {"frame", frame}, {"log", log_line}, {"random", random_integer},
        {"lookup", lookup}, {"get", get_property}, {"set", set_property},
        {"var_get", get_variable}, {"var_set", set_variable}, {"action", action},
        {NULL, NULL},
    };
    luaL_newlib(state, api);
    lua_setglobal(state, "vera");
}
