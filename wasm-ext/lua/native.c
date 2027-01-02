/* Native Lua never receives a game pointer. Each synchronous call copies ABI
 * values through scratch and the engine validates them with its SimHost. */
#include <stdint.h>
#include <limits.h>
#include <stddef.h>
#include <stdlib.h>
#include <string.h>
#include "lua.h"
#include "lauxlib.h"
#include "lualib.h"
#include "api.inc"

typedef int64_t (*HostCall)(void *, int, const int64_t *, unsigned char *, uint64_t *);
/* Match the trusted runtime's callback depth limit. A suspended caller
 * retains its own allowance while another plugin is running. */
enum { MAX_PLUGIN_DEPTH=16, ACTION_MODIFY=1022 };
typedef struct { lua_Integer slot; uint64_t remaining; } PluginSlice;
typedef struct {
    lua_State *state;
    PluginSlice slices[MAX_PLUGIN_DEPTH];
    unsigned depth;
    size_t used;
    HostCall call;
    void *host;
    uint64_t left, floor;
    int fatal;
    const char *source;
    size_t length;
    const void *events;
    int count, entry;
    int64_t *answer;
    unsigned char scratch[65536];
} VM;

static VM *owner(lua_State *L) { return *(VM **)lua_getextraspace(L); }
static void *allocate(void *ctx, void *ptr, size_t old, size_t size) {
    VM *v = ctx;
    if (!ptr) old = 0;
    if (!size) { free(ptr); v->used -= old; return NULL; }
    if (size > 16 * 1024 * 1024 - (v->used - old)) return NULL;
    void *next = realloc(ptr, size);
    if (next) v->used = v->used - old + size;
    return next;
}

static void count_ops(lua_State *L, lua_Debug *ar) {
    (void)ar;
    VM *v = owner(L);
    if (v->left < 100) { v->left = 0; v->fatal=1; luaL_error(L, "Lua instruction budget exhausted"); }
    v->left -= 100;
    if (v->floor && v->left<=v->floor) luaL_error(L,"plugin instruction limit");
}

/* Never longjmp across the Rust call frame. The host returns a sentinel
 * for faults; all Lua errors are raised here inside lua_pcall. */
static int invoke(lua_State *L, int op, const int64_t *a) {
    VM *v = owner(L);
    if (!v->host) return luaL_error(L, "inactive Lua context");
    /* Mirror the host's read-only decision contract. A script error in a
     * protected decision must not take the other plugins down with it.
     * The Rust host independently checks all entry points as before. */
    if (v->entry==5 && v->floor && ((op>=7 && op<=9) || (op>=12 && op<=17)))
        return luaL_error(L,"simulation write inside read-only decision");
    int64_t rc = v->call(v->host, op, a, v->scratch, &v->left);
    if (rc == INT64_MIN) { v->fatal=1; return luaL_error(L, "simulation call failed"); }
    /* A modifier or trigger already exists when the host returns. Record
     * ownership before a budget check, trigger_bind or Lua count hook can
     * interrupt the handoff to its regular SDK owner. No user code runs here. */
    /* Modify and the generic Modify action (also used by apply_many)
     * create identical handles. Neither path may escape owner cleanup. */
    int resource=(op==13 && a[0]==ACTION_MODIFY) ? 8 : op;
    if (!rc && (resource==8 || resource==14 || resource==15)) {
        /* The owner is independent of the runtime fuel floor. Standalone
         * scripts and the trusted dispatcher have no private table. */
        if (lua_rawgetp(L,LUA_REGISTRYINDEX,v)==LUA_TTABLE) {
            int64_t handle;
            if (op==15) {
                /* A failed trigger_bind undoes its own allocation. */
                handle=a[0];
                lua_pushnil(L);
            } else {
                memcpy(&handle,v->scratch,sizeof(handle));
                lua_pushinteger(L,resource);
            }
            lua_rawseti(L,-2,handle);
        }
        lua_pop(L,1);
    }
    if (v->floor && v->left<=v->floor) return luaL_error(L,"plugin host operation limit");
    return (int)rc;
}
#define CALL(op,...) invoke(L,op,(const int64_t[8]){__VA_ARGS__})
#define game_frame() ((uint32_t)CALL(0,0))
#define has_kind(a,b) CALL(3,a,b)
#define game_set(a,b,c) CALL(7,a,b,c)
#define del_mod(a) CALL(9,a)
#define game_var_set(a,b,c) CALL(12,a,b,c)
#define remove_trigger(a) CALL(15,a)
#define bind_trigger(a,b) CALL(16,a,b)

static int input(lua_State *L, const void *data, size_t len) {
    if (len > 60000) return luaL_error(L, "argument too long");
    if (len) memcpy(owner(L)->scratch+256,data,len);
    return (int)len;
}
#define game_log(s,n) CALL(2,256,input(L,s,n))
#define oreo_notify(to,id,p,n) CALL(17,to,id,256,input(L,p,n))
static int scalar(lua_State *L, int op, int64_t a, int b, void *out) {
    VM *v=owner(L);
    memset(v->scratch,0,8);
    int rc=CALL(op,a,b,0);
    memcpy(out,v->scratch,op==1 ? 4 : 8);
    return rc;
}
#define game_random(a,b,out) scalar(L,1,a,b,out)
#define game_get(a,b,out) scalar(L,6,a,b,out)
#define game_var_get(a,b,out) scalar(L,11,a,b,out)
static int lookup_id(lua_State *L,int kind,const char *s,size_t len,int *out) {
    int rc=CALL(4,kind,256,input(L,s,len),0);
    if (!rc) memcpy(out,owner(L)->scratch,4);
    return rc;
}
#define game_lookup(...) lookup_id(L,__VA_ARGS__)
static int reverse_id(lua_State *L,int kind,int id,char *out,int cap,int *n) {
    int rc=CALL(5,kind,id,256,cap,0);
    if (rc) return rc;
    memcpy(n,owner(L)->scratch,4);
    if (*n<0 || *n>cap) return 3;
    memcpy(out,owner(L)->scratch+256,*n);
    return 0;
}
#define reverse_name(...) reverse_id(L,__VA_ARGS__)
static int value64(lua_State *L,int rc,int64_t *out) {
    if (!rc) memcpy(out,owner(L)->scratch,8);
    return rc;
}
#define add_mod(a,b,c,d,e,f,g,o) value64(L,CALL(8,a,b,c,d,e,f,g,0),o)
#define create_trigger(p,n,o) value64(L,CALL(14,256,input(L,p,n),0),o)
static int find_objects(lua_State *L,const void *q,int len,int64_t *out,int limit,void *page) {
    int rc=CALL(10,256,input(L,q,len),4096,limit,0);
    if (rc) return rc;
    int count;
    memcpy(&count,owner(L)->scratch,4);
    if (count<0 || count>limit) return luaL_error(L,"bad result count");
    memcpy(page,owner(L)->scratch,16);
    memcpy(out,owner(L)->scratch+4096,count*8);
    return 0;
}
#define query_game(...) find_objects(L,__VA_ARGS__)
static int read_many(lua_State *L,const int64_t *refs,int n,const int *props,int m,int64_t *out,int *count) {
    unsigned char *p=owner(L)->scratch;
    memcpy(p+256,refs,n*8);
    memcpy(p+3072,props,m*4);
    memset(p,0,4);
    int rc=CALL(18,256,n,3072,m,4096,0);
    memcpy(count,p,4);
    if (*count<0 || *count>n*m) return luaL_error(L,"bad batch size");
    memcpy(out,p+4096,*count*8);
    return rc;
}
#define read_game(...) read_many(L,__VA_ARGS__)
typedef struct {
    int32_t id,arg,arg2,pad;
    int64_t value,value2,cell,house,other;
    const char *text;
    int32_t text_len;
} ActionParams;
_Static_assert(offsetof(ActionParams,text)==56,"action header layout");
static int submit(lua_State *L,int kind,int64_t target,const ActionParams *params,int64_t *result) {
    unsigned char *p=owner(L)->scratch+32;
    int offset=256;
    int n=input(L,params->text,params->text_len);
    memset(p,0,72);
    memcpy(p,params,56);
    if (n) memcpy(p+56,&offset,4);
    memcpy(p+60,&n,4);
    return value64(L,CALL(13,kind,target,32,72,0),result);
}
#define game_action(k,t,p,size,o) submit(L,k,t,p,o)
#define OREO_NATIVE_LUA
#include "bindings.h"
#include "gameplay.h"

/* Only the trusted bundle initializer receives these functions. User chunks
 * are text only, in private environments, without load/loadfile/debug. */
static int plugin_chunk(lua_State *L) {
    size_t n;
    const char *src=luaL_checklstring(L,1,&n);
    const char *name=luaL_checkstring(L,2);
    luaL_checktype(L,3,LUA_TTABLE);
    if (n>1024*1024 || owner(L)->entry!=0)
        return luaL_error(L,"invalid plugin chunk");
    if (luaL_loadbufferx(L,src,n,name,"t")) return lua_error(L);
    lua_pushvalue(L,3);
    if (!lua_setupvalue(L,-2,1)) return luaL_error(L,"missing plugin environment");
    return 1;
}
static int plugin_remaining(lua_State *L) {
    lua_pushinteger(L,(lua_Integer)owner(L)->left);
    return 1;
}

/* Same 32-byte trigger header + one EventDef as subscribe(), no
 * immediate actions. The host validates event type, scope and binding. */
static int plugin_decide(lua_State *L) {
    int32_t def[16]={0};
    int64_t handle=0, target=luaL_checkinteger(L,2);
    def[2]=2; def[3]=7; def[5]=1; def[6]=1;
    def[8]=integer32(L,1); def[11]=-1;
    int rc=create_trigger(def,sizeof def,&handle);
    if (!rc && target) {
        rc=bind_trigger(handle,target);
        if (rc) remove_trigger(handle);
    }
    return value_and_status(L,handle,rc);
}
static int plugin_publish(lua_State *L) {
    size_t n;
    const char *key=luaL_checklstring(L,2,&n);
    int remove=lua_isnoneornil(L,3);
    int64_t scope=luaL_checkinteger(L,1),value=remove?0:luaL_checkinteger(L,3);
    if (!n || n>192) return luaL_error(L,"bad published key");
    int rc=CALL(19,scope,input(L,key,n),value,remove);
    if (rc) return luaL_error(L,"too many published values");
    return 0;
}
/* Pure integer query. Run it during replay as well as normal dispatch. */
static int plugin_target_distance(lua_State *L) {
    int64_t args[8] = {0};
    for (int i = 0; i < 6; ++i) args[i] = luaL_checkinteger(L, i + 1);
    int distance = invoke(L, 23, args);
    if (distance < 0) return 0;
    lua_pushinteger(L, distance);
    return 1;
}
static int plugin_trace(lua_State *L) {
    size_t n;
    const char *message=luaL_checklstring(L,1,&n);
    if (n>320) n=320;
    CALL(20,0,input(L,message,n));
    return 0;
}
static void open_library(lua_State *L,const char *name,lua_CFunction open) {
    luaL_requiref(L,name,open,1);
    lua_pop(L,1);
}

static void initialize(lua_State *L,VM *v) {
    open_library(L,LUA_GNAME,luaopen_base);
    open_library(L,LUA_TABLIBNAME,luaopen_table);
    open_library(L,LUA_STRLIBNAME,luaopen_string);
    open_library(L,LUA_UTF8LIBNAME,luaopen_utf8);
    install_api(L);
    if (luaL_loadbufferx(L,api_source,sizeof(api_source)-1,"@api.lua","t")) lua_error(L);
    lua_call(L,0,2);
    lua_setfield(L,LUA_REGISTRYINDEX,"oreo_dispatch");
    lua_setfield(L,LUA_REGISTRYINDEX,"oreo_areas");
    const char signature[]="-- Oreo.Gameplay/1.0\n";
    if (v->length>=sizeof(signature)-1 && !memcmp(v->source,signature,sizeof(signature)-1)) {
        lua_pushcfunction(L,plugin_bootstrap); lua_setglobal(L,"_sdk_bootstrap");
        lua_pushcfunction(L,plugin_guard); lua_setglobal(L,"_sdk_guard");
        lua_pushcfunction(L,plugin_fail); lua_setglobal(L,"_sdk_fail");
        lua_pushcfunction(L,plugin_records); lua_setglobal(L,"_sdk_records");
        lua_pushcfunction(L,plugin_chunk); lua_setglobal(L,"_sdk_chunk");
        lua_pushcfunction(L,plugin_remaining); lua_setglobal(L,"_sdk_remaining");
        lua_pushcfunction(L,plugin_decide); lua_setglobal(L,"_sdk_decide");
        lua_pushcfunction(L,plugin_publish); lua_setglobal(L,"_sdk_publish");
        lua_pushcfunction(L,plugin_target_distance); lua_setglobal(L,"_sdk_target_distance");
        lua_pushcfunction(L,plugin_trace); lua_setglobal(L,"_sdk_trace");
        lua_pushcfunction(L,unsubscribe); lua_setglobal(L,"_sdk_off");
    }
    if (luaL_loadbufferx(L,v->source,v->length,"@rules.lua","t")) lua_error(L);
    lua_call(L,0,0);
}

/* A native Lua flight answer. Read raw fields only, within the protected
 * call. Invalid or partial vectors reject the whole answer before publication.
 * Slots 0..11 correspond to the fixed array in native_lua::Lua::run. */
static int flight_reply(lua_State *L, int64_t *out) {
    static const char *keys[]={"velocity","position","data"};
    int flags=0;
    for (int i=0;i<3;i++) {
        lua_pushstring(L,keys[i]); lua_rawget(L,-2);
        if (!lua_isnil(L,-1)) {
            if (!lua_istable(L,-1)) return 0;
            for (int j=0;j<(i==2?2:3);j++) {
                lua_rawgeti(L,-1,j+1);
                if (!i) {
                    if (lua_type(L,-1)!=LUA_TNUMBER) return 0;
                    lua_Number n=lua_tonumber(L,-1);
                    if (!(n>=-2048 && n<=2048)) return 0;
                    out[3+j]=(int64_t)(n*65536);
                } else {
                    if (!lua_isinteger(L,-1)) return 0;
                    lua_Integer n=lua_tointeger(L,-1);
                    if (i==1 && (n<INT32_MIN || n>INT32_MAX)) return 0;
                    out[3+i*3+j]=n;
                }
                lua_pop(L,1);
            }
            flags|=2<<i;
        }
        lua_pop(L,1);
    }
    lua_pushliteral(L,"detonate"); lua_rawget(L,-2);
    if (!lua_isnil(L,-1) && !lua_isboolean(L,-1)) return 0;
    if (lua_toboolean(L,-1)) flags|=1;
    lua_pop(L,1);
    lua_pushliteral(L,"target"); lua_rawget(L,-2);
    if (!lua_isnil(L,-1)) {
        if (!lua_isinteger(L,-1)) return 0;
        out[11]=lua_tointeger(L,-1);
        if (!out[11]) return 0;
    }
    if (flags || out[11]) {
        out[2]=flags;
        out[1]=1;
        out[0]=2;
    }
    return 0;
}

static int run(lua_State *L) {
    VM *v=owner(L);
    if (v->entry==0) initialize(L,v);
    else if (v->entry==4) dispatch_events(L,v->events,v->count);
    else if (v->entry==5) {
        Event event;
        int64_t values[2];
        if (v->count!=2) return luaL_error(L,"invalid decision record");
        memcpy(&event,v->events,sizeof event);
        memcpy(values,(const char *)v->events+sizeof event,sizeof values);
        lua_getglobal(L,"on_decide");
        push_event(L,&event);
        lua_pushinteger(L,values[0]);
        lua_pushinteger(L,values[1]);
        lua_call(L,3,1);
        if (event.kind==1036 && lua_istable(L,-1)) return flight_reply(L,v->answer);
        if (!lua_isnil(L,-1)) {
            v->answer[1]=luaL_checkinteger(L,-1);
            v->answer[0]=1;
        }
    }
    else if (v->entry==6) {
        int64_t sender;
        const unsigned char *p=v->events;
        if (v->count!=1 || p[8]>96) return luaL_error(L,"invalid command record");
        memcpy(&sender,p,sizeof sender);
        lua_getglobal(L,"on_message");
        lua_pushinteger(L,sender);
        lua_pushlstring(L,(const char *)p+9,p[8]);
        lua_call(L,2,0);
    }
    else {
        if (v->entry==2) {
            lua_getfield(L,LUA_REGISTRYINDEX,"oreo_areas");
            lua_pushinteger(L,game_frame());
            lua_call(L,1,0);
        }
        if (lua_getglobal(L,v->entry==1 ? "on_start" : "on_frame")!=LUA_TNIL) {
            lua_pushinteger(L,game_frame());
            lua_call(L,1,0);
        }
    }
    return 0;
}

VM *oreo_lua_create(HostCall callback) {
    VM *v=calloc(1,sizeof(*v));
    if (!v) return NULL;
    v->state=lua_newstate(allocate,v);
    if (!v->state) { free(v); return NULL; }
    *(VM **)lua_getextraspace(v->state)=v;
    v->call=callback;
    return v;
}
void oreo_lua_destroy(VM *v) {
    lua_close(v->state);
    free(v);
}
int oreo_lua_check(const char *source,size_t length,char *error) {
    VM *v=oreo_lua_create(NULL);
    if (!v) return LUA_ERRMEM;
    int rc=luaL_loadbufferx(v->state,source,length,"@plugin","t");
    if (rc && lua_type(v->state,-1)==LUA_TSTRING) {
        size_t n;
        const char *message=lua_tolstring(v->state,-1,&n);
        memcpy(error,message,n<239?n:239);
    }
    oreo_lua_destroy(v);
    return rc;
}
int oreo_lua_run(VM *v,void *host,int entry,uint64_t *left,const char *src,size_t len,
                 const void *events,int count,char *error,int64_t *answer) {
    lua_State *L=v->state;
    v->host=host; v->answer=answer; v->entry=entry; v->left=*left; v->floor=0; v->depth=0; v->fatal=0;
    v->source=src; v->length=len; v->events=events; v->count=count;
    lua_sethook(L,count_ops,LUA_MASKCOUNT,100);
    lua_pushcfunction(L,run);
    int rc=lua_pcall(L,0,0,0);
    lua_sethook(L,NULL,0,0);
    v->host=NULL; v->answer=NULL; v->source=NULL; v->events=NULL;
    *left=v->left;
    if (rc && lua_type(L,-1)==LUA_TSTRING) {
        size_t n;
        const char *message=lua_tolstring(L,-1,&n);
        memcpy(error,message,n<239?n:239);
    }
    lua_settop(L,0);
    return rc;
}

/* Local presentation VM. This state never opens game imports or libraries
 * for files, clocks, native code or networking. Each callback returns a
 * bounded UTF-8 description, parsed and validated by the presentation host. */
static int ui_call(lua_State *L) {
    VM *v=owner(L);
    if (v->entry==0) {
        open_library(L,LUA_GNAME,luaopen_base);
        open_library(L,LUA_TABLIBNAME,luaopen_table);
        open_library(L,LUA_STRLIBNAME,luaopen_string);
        open_library(L,LUA_UTF8LIBNAME,luaopen_utf8);
        if (luaL_loadbufferx(L,v->source,v->length,"@presentation.lua","t"))
            return lua_error(L);
        lua_call(L,0,1);
    } else {
        lua_getglobal(L,"_ui_event");
        lua_pushlstring(L,v->source,v->length);
        for (int i=0;i<5;i++) {
            int64_t n;
            memcpy(&n,(const char*)v->events+i*8,8);
            lua_pushinteger(L,n);
        }
        lua_call(L,6,1);
    }
    if (lua_type(L,-1)!=LUA_TSTRING) return luaL_error(L,"UI callback must return a string");
    return 1;
}
int oreo_ui_run(VM *v,int entry,const char *text,size_t length,
                const int64_t *event,char *out,size_t size) {
    lua_State *L=v->state;
    v->entry=entry; v->left=entry?200000:2000000;
    v->source=text; v->length=length; v->events=event;
    lua_sethook(L,count_ops,LUA_MASKCOUNT,100);
    lua_pushcfunction(L,ui_call);
    int rc=lua_pcall(L,0,1,0);
    lua_sethook(L,NULL,0,0);
    v->source=NULL; v->events=NULL;
    size_t n=0;
    if (lua_type(L,-1)==LUA_TSTRING) {
        const char *s=lua_tolstring(L,-1,&n);
        if (n<size) { memcpy(out,s,n); out[n]=0; }
        else rc=LUA_ERRMEM;
    }
    lua_settop(L,0);
    return rc ? -1 : (int)n;
}
