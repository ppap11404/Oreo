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


/* A mandatory rule may fail inside an optional consumer. The failure must
 * propagate through every enclosing guard, including cross-plugin events. */
static int plugin_fail(lua_State *L) {
    const char *id=luaL_checkstring(L,1);
    lua_Integer reason=luaL_checkinteger(L,2);
    owner(L)->fatal=1;
    return luaL_error(L,"%s mandatory gameplay failed (%I)",id,reason);
}

/* Protect only a gameplay callback. The caller cannot opt into catching
 * VM faults or host traps. Never longjmp through a Rust frame. Errors in a
 * nested call must propagate if its caller's allowance was also exhausted. */
static int plugin_guard(lua_State *L) {
    VM *v=owner(L);
    lua_Integer slot=luaL_checkinteger(L,1);
    lua_Integer allowance=luaL_checkinteger(L,2);
    luaL_checktype(L,3,LUA_TTABLE);
    luaL_checktype(L,4,LUA_TFUNCTION);
    uint64_t parent=v->floor;
    /* Keep enough fuel for the dispatcher to isolate a failed plugin. */
    uint64_t reserve=parent ? parent+1024 : 8192;
    if (allowance<=0 || v->left<=reserve+100) {
        lua_pushinteger(L,2);
        lua_pushnil(L);
        return 2;
    }
    uint64_t quota=(uint64_t)allowance;
    v->floor=quota>=v->left-reserve ? reserve : v->left-quota;
    /* The registry holds the current plugin's private acquisition table.
     * Save its parent on this call's stack across nested plugin callbacks.
     * Restore even when a hook or a host call aborts the callback. */
    lua_rawgetp(L,LUA_REGISTRYINDEX,v);
    lua_pushvalue(L,3);
    lua_rawsetp(L,LUA_REGISTRYINDEX,v);
    lua_replace(L,3);
    int status=lua_pcall(L,lua_gettop(L)-4,1,0);
    lua_pushvalue(L,3);
    lua_rawsetp(L,LUA_REGISTRYINDEX,v);
    int spent=v->left<=v->floor;
    v->floor=parent;
    if (status!=LUA_OK && (v->fatal || status!=LUA_ERRRUN ||
            (parent && v->left<=parent))) return lua_error(L);
    if (status==LUA_OK && !spent) {
        lua_pushinteger(L,0);
        lua_insert(L,-2);
    } else {
        /* Diagnostic text can contain pointers or vary between machines.
         * It never enters gameplay, replay data, fuel accounting or hashes. */
        if (status!=LUA_OK && lua_type(L,-1)==LUA_TSTRING) {
            size_t n;
            const char *msg=lua_tolstring(L,-1,&n);
            if (n>384) n=384;
            memcpy(v->scratch+256,msg,n);
            int64_t args[8]={slot,(int64_t)n};
            v->call(v->host,22,args,v->scratch,&v->left);
        }
        lua_pop(L,1);
        lua_pushinteger(L,spent ? 2 : 1);
        lua_pushnil(L);
    }
    return 2;
}
