/* Private SDK imports. No pointers, variable-size structures or handles cross
 * this boundary. The Rust owner validates requests and charges operation costs.
 * Scratch is borrowed only while invoke is active; no Lua call can interleave. */
static int plugin_records(lua_State *L) {
    VM *v=owner(L);
    int64_t args[8]={0};
    for (int i=0;i<5;i++) args[i]=luaL_checkinteger(L,i+1);
    if (!lua_isnoneornil(L,6)) {
        luaL_checktype(L,6,LUA_TTABLE);
        size_t n=lua_rawlen(L,6);
        if (n>256) return luaL_error(L,"expected <=256 record words");
        for (size_t i=0;i<n;i++) {
            lua_rawgeti(L,6,i+1);
            int64_t word=luaL_checkinteger(L,-1);
            lua_pop(L,1);
            memcpy(v->scratch+256+i*8,&word,8);
        }
        args[5]=(int64_t)n;
    }
    int status=invoke(L,21,args);
    if (status) {
        lua_pushnil(L);
        lua_pushinteger(L,status);
        return 2;
    }
    uint32_t n;
    memcpy(&n,v->scratch,4);
    if (n>512) return luaL_error(L,"invalid record reply");
    lua_createtable(L,n,0);
    for (uint32_t i=0;i<n;i++) {
        int64_t word;
        memcpy(&word,v->scratch+4096+i*8,8);
        lua_pushinteger(L,word);
        lua_rawseti(L,-2,i+1);
    }
    return 1;
}
