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

/* Reserve fuel for all active dispatchers independently of which plugin
 * is running. Subtracting an allowance from the remaining VM budget turns
 * it into the absolute floor checked by both the count hook and invoke. */
static uint64_t plugin_reserve(unsigned depth) { return 8192+1024*depth; }
static uint64_t plugin_floor(uint64_t left,uint64_t allowance,unsigned depth) {
    uint64_t reserve=plugin_reserve(depth);
    return left<=reserve || allowance>=left-reserve ? reserve : left-allowance;
}

/* Exchange the acquisition table on the call stack with the current
 * owner. Recursive exports restore their caller's table on return. */
static void plugin_swap_owner(lua_State *L,int index) {
    VM *v=owner(L);
    lua_rawgetp(L,LUA_REGISTRYINDEX,v);
    lua_pushvalue(L,index);
    lua_rawsetp(L,LUA_REGISTRYINDEX,v);
    lua_replace(L,index);
}

/* A campaign may already have houses during top-level code and on_load.
 * Track handles there as well. Keep the normal initialization budget and
 * let errors propagate to the outer VM call, aborting the launch. */
static int plugin_bootstrap(lua_State *L) {
    luaL_checktype(L,1,LUA_TTABLE);
    luaL_checktype(L,2,LUA_TFUNCTION);
    plugin_swap_owner(L,1);
    lua_call(L,lua_gettop(L)-2,1);
    plugin_swap_owner(L,1);
    return 1;
}

/* Protect only a gameplay callback. The caller cannot opt into catching
 * VM faults or host traps. Never longjmp through a Rust frame. */
static int plugin_guard(lua_State *L) {
    VM *v=owner(L);
    lua_Integer slot=luaL_checkinteger(L,1);
    lua_Integer allowance=luaL_checkinteger(L,2);
    luaL_checktype(L,3,LUA_TTABLE);
    luaL_checktype(L,4,LUA_TFUNCTION);
    unsigned depth=v->depth;
    if (depth>=MAX_PLUGIN_DEPTH) return luaL_error(L,"excessive plugin nesting");
    uint64_t reserve=plugin_reserve(depth);
    if (depth && (v->left<=reserve+100 || v->left<=v->floor))
        return luaL_error(L,"caller has no fuel for another callback");
    if (allowance<=0 || v->left<=reserve+100) {
        lua_pushinteger(L,2);
        lua_pushnil(L);
        return 2;
    }
    /* Pause the parent. A -> B charges B, while A -> B -> A must reuse
     * the allowance left by A. Otherwise re-entry can reset a frame quota. */
    if (depth) v->slices[depth-1].remaining=v->left-v->floor;
    PluginSlice *outer=NULL;
    uint64_t quota=(uint64_t)allowance;
    for (unsigned i=depth;i>0;i--) {
        if (v->slices[i-1].slot==slot) {
            outer=&v->slices[i-1];
            if (quota>outer->remaining) quota=outer->remaining;
            break;
        }
    }
    /* The registry holds the current plugin's private acquisition table.
     * Save its parent on this call's stack across nested plugin callbacks.
     * Restore even when a hook or a host call aborts the callback. */
    plugin_swap_owner(L,3);
    v->slices[depth].slot=slot;
    v->floor=plugin_floor(v->left,quota,depth);
    v->depth=depth+1;
    int status=lua_pcall(L,lua_gettop(L)-4,1,0);
    int spent=v->left<=v->floor;
    if (outer) outer->remaining=spent ? 0 : v->left-v->floor;
    v->depth=depth;
    v->floor=depth ? plugin_floor(v->left,v->slices[depth-1].remaining,depth-1) : 0;
    plugin_swap_owner(L,3);
    if (status!=LUA_OK && (v->fatal || status!=LUA_ERRRUN ||
            (depth && v->left<=v->floor))) return lua_error(L);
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
