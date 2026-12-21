//! Minimal Lua 5.4 C API bindings — only the functions we actually use.
//!
//! Naming follows the C API exactly (camelCase, uppercase `L` parameter)
//! for easy cross-referencing with the Lua source.

#![allow(non_snake_case, non_upper_case_globals, dead_code)]

use core::ffi::{c_int, c_void};

// Opaque Lua state
pub enum LuaState {}

pub type LuaCFunction = extern "C" fn(L: *mut LuaState) -> c_int;

// ── Type constants ──────────────────────────────────────────────────────────

pub const LUA_OK: c_int = 0;
pub const LUA_MULTRET: c_int = -1;

pub const LUA_TNIL: c_int = 0;
pub const LUA_TBOOLEAN: c_int = 1;
pub const LUA_TLIGHTUSERDATA: c_int = 2;
pub const LUA_TNUMBER: c_int = 3;
pub const LUA_TSTRING: c_int = 4;
pub const LUA_TTABLE: c_int = 5;
pub const LUA_TFUNCTION: c_int = 6;
pub const LUA_TUSERDATA: c_int = 7;
pub const LUA_TTHREAD: c_int = 8;

// ── State management ────────────────────────────────────────────────────────

extern "C" {
    pub fn luaL_newstate() -> *mut LuaState;
    pub fn lua_close(L: *mut LuaState);
    pub fn luaL_openlibs(L: *mut LuaState);
}

// ── Stack manipulation ──────────────────────────────────────────────────────

extern "C" {
    pub fn lua_gettop(L: *mut LuaState) -> c_int;
    pub fn lua_settop(L: *mut LuaState, idx: c_int);
    pub fn lua_pushvalue(L: *mut LuaState, idx: c_int);
    pub fn lua_checkstack(L: *mut LuaState, sz: c_int) -> c_int;
}

// ── Push functions ──────────────────────────────────────────────────────────

extern "C" {
    pub fn lua_pushnil(L: *mut LuaState);
    pub fn lua_pushnumber(L: *mut LuaState, n: f64);
    pub fn lua_pushinteger(L: *mut LuaState, n: i64);
    pub fn lua_pushstring(L: *mut LuaState, s: *const core::ffi::c_char) -> *const core::ffi::c_char;
    pub fn lua_pushlstring(L: *mut LuaState, s: *const core::ffi::c_char, len: usize) -> *const core::ffi::c_char;
    pub fn lua_pushboolean(L: *mut LuaState, b: c_int);
    pub fn lua_pushcclosure(L: *mut LuaState, f: LuaCFunction, n: c_int);
    pub fn lua_pushlightuserdata(L: *mut LuaState, p: *mut c_void);
}

/// Convenience: push a C function with 0 upvalues (equivalent to C macro
/// `lua_pushcfunction(L, f)`).
#[inline(always)]
pub unsafe fn lua_pushcfunction(L: *mut LuaState, f: LuaCFunction) {
    unsafe { lua_pushcclosure(L, f, 0) }
}

// ── Get / set globals ───────────────────────────────────────────────────────

extern "C" {
    pub fn lua_getglobal(L: *mut LuaState, name: *const core::ffi::c_char) -> c_int;
    pub fn lua_setglobal(L: *mut LuaState, name: *const core::ffi::c_char);
}

// ── Type checking / conversion ──────────────────────────────────────────────

extern "C" {
    pub fn lua_type(L: *mut LuaState, idx: c_int) -> c_int;
    pub fn lua_typename(L: *mut LuaState, tp: c_int) -> *const core::ffi::c_char;
    pub fn lua_tonumberx(L: *mut LuaState, idx: c_int, isnum: *mut c_int) -> f64;
    pub fn lua_tointegerx(L: *mut LuaState, idx: c_int, isnum: *mut c_int) -> i64;
    pub fn lua_tolstring(L: *mut LuaState, idx: c_int, len: *mut usize) -> *const core::ffi::c_char;
    pub fn lua_toboolean(L: *mut LuaState, idx: c_int) -> c_int;
    pub fn lua_isnumber(L: *mut LuaState, idx: c_int) -> c_int;
    pub fn lua_isstring(L: *mut LuaState, idx: c_int) -> c_int;
    pub fn lua_touserdata(L: *mut LuaState, idx: c_int) -> *mut c_void;
}

// ── Function calls ──────────────────────────────────────────────────────────

extern "C" {
    pub fn lua_pcallk(
        L: *mut LuaState,
        nargs: c_int,
        nresults: c_int,
        errfunc: c_int,
        ctx: i64,
        k: *mut c_void, // lua_KFunction (not used in our sync path)
    ) -> c_int;
}

/// Convenience: lua_pcall with no continuation (sync path).
#[inline(always)]
pub unsafe fn lua_pcall(L: *mut LuaState, nargs: c_int, nresults: c_int, errfunc: c_int) -> c_int {
    unsafe { lua_pcallk(L, nargs, nresults, errfunc, 0, core::ptr::null_mut()) }
}

// ── Auxiliary library ───────────────────────────────────────────────────────

extern "C" {
    pub fn luaL_loadstring(L: *mut LuaState, s: *const core::ffi::c_char) -> c_int;
    pub fn luaL_loadbufferx(
        L: *mut LuaState,
        buff: *const core::ffi::c_char,
        sz: usize,
        name: *const core::ffi::c_char,
        mode: *const core::ffi::c_char,
    ) -> c_int;
    pub fn luaL_ref(L: *mut LuaState, t: c_int) -> c_int;
    pub fn luaL_unref(L: *mut LuaState, t: c_int, refid: c_int);
    pub fn luaL_checknumber(L: *mut LuaState, arg: c_int) -> f64;
    pub fn luaL_checkinteger(L: *mut LuaState, arg: c_int) -> i64;
    pub fn luaL_checklstring(L: *mut LuaState, arg: c_int, len: *mut usize) -> *const core::ffi::c_char;
    pub fn luaL_optlstring(
        L: *mut LuaState,
        arg: c_int,
        def: *const core::ffi::c_char,
        len: *mut usize,
    ) -> *const core::ffi::c_char;
    pub fn luaL_error(L: *mut LuaState, fmt: *const core::ffi::c_char, ...) -> c_int;
}

/// Convenience: luaL_loadbuffer without mode parameter (defaults to text mode).
#[inline(always)]
pub unsafe fn luaL_loadbuffer(
    L: *mut LuaState,
    buff: *const core::ffi::c_char,
    sz: usize,
    name: *const core::ffi::c_char,
) -> c_int {
    unsafe { luaL_loadbufferx(L, buff, sz, name, core::ptr::null()) }
}

// ── Table manipulation ─────────────────────────────────────────────────────

extern "C" {
    /// Create a new table and push it onto the stack.
    /// `narray` =预估数组部分元素数, `nrec` = 预估哈希部分元素数.
    pub fn lua_createtable(L: *mut LuaState, narr: c_int, nrec: c_int);
    /// Do `t[k] = v` where `v` is at the top of the stack. Pops value.
    pub fn lua_setfield(L: *mut LuaState, idx: c_int, k: *const core::ffi::c_char);
    /// Push `t[k]` onto the stack. Returns the type of the pushed value.
    pub fn lua_getfield(L: *mut LuaState, idx: c_int, k: *const core::ffi::c_char) -> c_int;
    /// Do `t[n] = v` where `v` is at the top of the stack. Pops value.
    pub fn lua_rawseti(L: *mut LuaState, idx: c_int, n: core::ffi::c_long);
    /// Push `t[n]` onto the stack. Returns the type of the pushed value.
    pub fn lua_rawgeti(L: *mut LuaState, idx: c_int, n: core::ffi::c_long) -> c_int;
    /// Pops a key from the stack, and pushes a key-value pair from the table
    /// at the given index (the "next" pair). Returns 0 when no more pairs.
    pub fn lua_next(L: *mut LuaState, idx: c_int) -> c_int;
    /// Convert the acceptable index `idx` to an absolute index.
    pub fn lua_absindex(L: *mut LuaState, idx: c_int) -> c_int;
    /// Returns the "raw" length of the value at the given index.
    pub fn lua_rawlen(L: *mut LuaState, idx: c_int) -> c_int;
}

/// Create a new empty table and push it onto the stack.
#[inline(always)]
pub unsafe fn lua_newtable(L: *mut LuaState) {
    unsafe { lua_createtable(L, 0, 0) }
}

/// Convenience: push a C function with upvalues from the stack.
/// Pops `n` values from the stack to use as upvalues.
#[inline(always)]
pub unsafe fn lua_pushcclosure_n(L: *mut LuaState, f: LuaCFunction, n: c_int) {
    unsafe { lua_pushcclosure(L, f, n) }
}
