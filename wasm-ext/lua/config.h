/* Only the game's Wasm imports may reach the host. Lua errors terminate the
 * guest through the same Wasm trap used by other simulation modules. */
struct lua_State;
_Noreturn void vera_lua_fault(struct lua_State *state, int status);
#define LUAI_THROW(L, c) vera_lua_fault((L), (c)->status)
#define LUAI_TRY(L, c, a) do { a } while (0)
#define luai_jmpbuf int
#define luai_makeseed(L) 0x56455241u
#define l_randomizePivot() 0x56455241u
#define lua_getlocaledecpoint() '.'
#define l_signalT int
