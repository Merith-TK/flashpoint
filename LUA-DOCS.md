# Flashpoint Lua API Reference

This document covers the **non-standard** Lua 5.4 functions and modules
provided by the Flashpoint recovery environment. Standard Lua 5.4 (base,
string, math, table, utf8 libraries) is available via `luaL_openlibs` and
works as documented in the [Lua 5.4 Reference Manual](https://www.lua.org/manual/5.4/).

> **Recovery environment.** The REPL accessible via `flashpoint console` → `lua`
> runs in a **permissive** recovery environment. There is no sandboxing. All
> host API functions are available directly, including direct filesystem access
> and script execution. Functions that would normally be restricted in a
> production `flashpoint.lua` boot-rom are exposed here for debugging and
> development.

---

## Quick Reference

### Globals

| Function                 | Returns       | Description                                 |
|--------------------------|---------------|---------------------------------------------|
| `print(...)`             | nothing       | Write to UART console (standard Lua)        |
| `sleep(ms)`              | nothing       | Block execution for `ms` milliseconds       |
| `event()`                | string or nil | Poll for the next input event               |
| `dofile(path, ...)`      | any           | Load and execute a Lua file from SD card    |
| `loadfile(path)`         | chunk or nil  | Load a Lua file without executing it        |

### `screen.*` — Display Primitives

| Function                          | Returns | Description                        |
|-----------------------------------|---------|------------------------------------|
| `screen.text(x, y, s, fg, bg)`   | nothing | Render 8×8 bitmap text             |
| `screen.rect(x, y, w, h, c)`     | nothing | Filled rectangle                   |
| `screen.pixel(x, y, c)`          | nothing | Single pixel                       |
| `screen.fill(c)`                  | nothing | Fill entire screen                 |
| `screen.clear()`                  | nothing | Fill with black                    |
| `screen.width()`                  | integer | Display width in pixels            |
| `screen.height()`                 | integer | Display height in pixels           |

### `color` — Color Construction

| Function                  | Returns   | Description                          |
|---------------------------|-----------|--------------------------------------|
| `color.rgb(r, g, b)`     | integer   | Create RGB565 from 0-255 components  |
| `color.hex("#RRGGBB")`   | integer   | Create RGB565 from hex string        |
| `color.hex(0xRRGGBB)`    | integer   | Create RGB565 from hex integer       |
| `color.r(c)`             | integer   | Extract red (0-255) from RGB565      |
| `color.g(c)`             | integer   | Extract green (0-255) from RGB565    |
| `color.b(c)`             | integer   | Extract blue (0-255) from RGB565     |

**Named constants:** `color.BLACK`, `color.WHITE`, `color.RED`, `color.GREEN`,
`color.BLUE`, `color.YELLOW`, `color.CYAN`, `color.MAGENTA`, `color.ORANGE`

### `fs.*` — Filesystem Access

| Function                  | Returns           | Description                    |
|---------------------------|-------------------|--------------------------------|
| `fs.read(path)`           | string or nil,err | Read file contents             |
| `fs.write(path, data)`    | true or nil,err   | Write/create file              |
| `fs.append(path, data)`   | true or nil,err   | Append to file                 |
| `fs.exists(path)`         | boolean           | Check if file exists           |
| `fs.is_dir(path)`         | boolean           | Check if path is a directory   |
| `fs.size(path)`           | integer or nil,err| Get file size in bytes         |
| `fs.list(path)`           | array or nil,err  | List directory contents        |
| `fs.mkdir(path)`          | true or nil,err   | Create directory               |
| `fs.delete(path)`         | true or nil,err   | Delete file                    |

### `hw.*` — Hardware Access

| Function                 | Returns             | Description                   |
|--------------------------|---------------------|-------------------------------|
| `hw.led(r, g, b)`       | true or nil,err     | Set status LED color          |
| `hw.battery()`          | integer             | Battery percent (0-100)       |
| `hw.touch()`            | x, y or nil         | Poll touch coordinates        |
| `hw.devices()`          | array               | List available hardware       |

---

## `print(...)` — Standard Lua

```lua
print(...)
```

Standard Lua `print` — writes each argument to stdout (UART0 on ESP32),
separated by tabs, with a trailing newline. Does **not** write to the display.

Use `screen.text()` for display output.

**Returns:** nothing.

---

## `sleep(ms)`

```lua
sleep(ms)
```

Block execution for `ms` milliseconds. Resolution is approximately 1 ms but
may be longer depending on the FreeRTOS tick rate.

**Warning:** This is a **blocking** call. While sleeping, no events are
processed and the UART REPL is unresponsive.

**Returns:** nothing.

---

## `event()`

```lua
local evt = event()
```

Poll for the next input event. Returns the event name as a string, or `nil` if
no event is pending. Events are consumed from a hardware queue.

| String          | Source                                    |
|-----------------|-------------------------------------------|
| `"up"`          | D-pad up                                  |
| `"down"`        | D-pad down                                |
| `"left"`        | D-pad left                                |
| `"right"`       | D-pad right                               |
| `"select"`      | Select / Start button                     |
| `"back"`        | Back / Menu button                        |
| `"battery_low"` | Battery critically low (CYD)              |
| `"hibernate"`   | Hibernate warning (CYD)                   |
| `nil`           | No event pending                          |

**Returns:** string or `nil`.

---

## `dofile(path, ...)`

```lua
dofile("/SCRIPTS/demo.lua")
dofile("/GAMES/DOOM/init.lua", arg1, arg2)
```

Load a Lua script from the SD card, compile it, and execute it. All global
variables (including `screen`, `color`, `fs`, `hw`) are available inside the
executed script. Additional arguments after `path` are passed to the chunk.

This is the primary mechanism for **manually loading bootroms** in the recovery
environment.

**Error handling:** On compile or runtime errors, propagates the error (like
standard Lua `dofile`).

**Returns:** all values returned by the chunk.

---

## `loadfile(path)`

```lua
local chunk = loadfile("/SCRIPTS/utils.lua")
if chunk then chunk() end
```

Load a Lua script from the SD card and compile it, but do **not** execute it.
Returns the compiled chunk as a function, or `nil` plus an error message.

**Returns:** function or `nil, error_string`.

---

## `screen.*` — Display Primitives

All color arguments (`c`, `fg`, `bg`) accept either:
- A raw RGB565 integer (e.g., `0xF800`)
- The result of `color.rgb()` or `color.hex()` (also RGB565 integers)

### `screen.text(x, y, text, fg, bg)`

```lua
screen.text(10, 20, "Score: 100", color.WHITE, color.BLACK)
screen.text(0, 0, "hello", 0xFFFF, 0x0000)  -- raw RGB565 also works
```

Render text at pixel coordinates `(x, y)` using the built-in 8×8 bitmap font.
Foreground and background colors are required.

**Returns:** nothing.

### `screen.rect(x, y, w, h, color)`

```lua
screen.rect(50, 50, 100, 30, color.RED)
screen.rect(0, 0, screen.width(), 20, 0x07E0)  -- green banner
```

Draw a filled rectangle at `(x, y)` with dimensions `(w, h)`.

**Returns:** nothing.

### `screen.pixel(x, y, color)`

```lua
screen.pixel(120, 160, color.YELLOW)
```

Set a single pixel at `(x, y)`.

**Returns:** nothing.

### `screen.fill(color)`

```lua
screen.fill(color.BLUE)
screen.fill(0x0000)  -- black
```

Fill the entire display with a solid color.

**Returns:** nothing.

### `screen.clear()`

```lua
screen.clear()
```

Fill the entire display with black. Equivalent to `screen.fill(color.BLACK)`.

**Returns:** nothing.

### `screen.width()` / `screen.height()`

```lua
local w, h = screen.width(), screen.height()
print(w .. "x" .. h)
```

Return the display dimensions in pixels.

**Returns:** integer.

---

## `color` — Color Construction

Colors in Flashpoint are **RGB565 16-bit integers**. The `color` module provides
constructors, decomposers, and named constants.

### Constructors

```lua
color.rgb(255, 128, 0)      -- → 0xFD20 (orange)
color.hex("#FF8000")         -- → 0xFD20
color.hex("FF8000")          -- → 0xFD20 (no # prefix OK)
color.hex(0xFF8000)          -- → 0xFD20 (integer input)
```

### Decomposers

```lua
local c = color.rgb(255, 128, 0)
color.r(c)    -- 255
color.g(c)    -- 128
color.b(c)    -- 0
```

### Named Constants

```lua
color.BLACK      -- 0x0000
color.WHITE      -- 0xFFFF
color.RED        -- 0xF800
color.GREEN      -- 0x07E0
color.BLUE       -- 0x001F
color.YELLOW     -- 0xFFE0
color.CYAN       -- 0x07FF
color.MAGENTA    -- 0xF81F
color.ORANGE     -- 0xFD20
```

---

## `fs.*` — Filesystem Access

The `fs` module provides direct access to the SD card filesystem (FAT32 or
exFAT, auto-detected). All paths are absolute from the root (e.g.,
`"/GAMES/DOOM/doom.lua"`).

All functions follow the standard Lua error convention: return the value on
success, or `nil, error_string` on failure.

### `fs.read(path)`

```lua
local data = fs.read("/SCRIPTS/utils.lua")
if data then
    print(#data .. " bytes")
end
```

Read an entire file into a string. Maximum file size: 256 KB.

**Returns:** string or `nil, error`.

### `fs.write(path, data)`

```lua
fs.write("/TEST/hello.txt", "Hello, world!")
```

Create or overwrite a file with the given string data.

**Returns:** `true` or `nil, error`.

### `fs.append(path, data)`

```lua
fs.append("/LOGS/boot.log", "boot complete\n")
```

Append data to an existing file, or create it if it doesn't exist.

**Returns:** `true` or `nil, error`.

### `fs.exists(path)`

```lua
if fs.exists("/GAMES/DOOM/doom.lua") then
    dofile("/GAMES/DOOM/doom.lua")
end
```

**Returns:** `true` or `false`.

### `fs.is_dir(path)`

```lua
if fs.is_dir("/GAMES") then
    local entries = fs.list("/GAMES")
end
```

**Returns:** `true` or `false`.

### `fs.size(path)`

```lua
local bytes = fs.size("/GAMES/DOOM/doom.lua")
print(bytes .. " bytes")
```

**Returns:** integer or `nil, error`.

### `fs.list(path)`

```lua
local entries = fs.list("/")
for _, e in ipairs(entries) do
    if e.is_dir then
        print("[dir]  " .. e.name)
    else
        print("[file] " .. e.name .. " (" .. e.size .. " bytes)")
    end
end
```

List directory contents. Returns an array of tables, each with:
- `name` (string) — entry name
- `is_dir` (boolean) — `true` for directories
- `size` (integer) — file size in bytes (0 for directories)

**Returns:** array of tables or `nil, error`.

### `fs.mkdir(path)`

```lua
fs.mkdir("/TEST")
fs.mkdir("/TEST/subdir")
```

**Returns:** `true` or `nil, error`.

### `fs.delete(path)`

```lua
fs.delete("/TEST/hello.txt")
```

**Returns:** `true` or `nil, error`.

---

## `hw.*` — Hardware Access

### `hw.led(r, g, b)`

```lua
hw.led(255, 0, 0)    -- red
hw.led(0, 255, 0)    -- green
hw.led(0, 0, 0)      -- off
```

Set the RGB status LED (CYD-specific). Each component is 0-255.

**Returns:** `true` or `nil, "not supported"`.

### `hw.battery()`

```lua
local pct = hw.battery()
if pct < 20 then
    screen.text(0, 0, "LOW BATTERY!", color.RED, color.BLACK)
end
```

Return battery percentage (0-100).

**Returns:** integer.

### `hw.touch()`

```lua
local x, y = hw.touch()
if x then
    screen.pixel(x, y, color.WHITE)
end
```

Poll for touch input. Returns x, y coordinates if the screen is being
touched, or `nil` if not.

**Returns:** x, y (two values) or `nil`.

### `hw.devices()`

```lua
local devs = hw.devices()
for _, d in ipairs(devs) do
    print(d.type, d.name)
end
-- Output:
-- display  screen
-- led      status
-- battery  main
-- touch    touchscreen
```

List all available hardware devices. Each entry has `type` and `name` fields.

**Returns:** array of tables.

---

## Standard Lua Libraries

The following standard Lua 5.4 libraries are loaded by `luaL_openlibs`:

| Library   | Key functions                                                     |
|-----------|-------------------------------------------------------------------|
| base      | `print`, `type`, `tostring`, `tonumber`, `error`, `pcall`, `xpcall`, `assert`, `select`, `ipairs`, `pairs`, `next`, `rawget`, `rawset`, `rawequal`, `rawlen`, `setmetatable`, `getmetatable`, `collectgarbage`, `dofile`, `loadfile`, `load`, `require` |
| string    | `byte`, `char`, `dump`, `find`, `format`, `gmatch`, `gsub`, `len`, `lower`, `match`, `rep`, `reverse`, `sub`, `upper` |
| math      | `abs`, `acos`, `asin`, `atan`, `ceil`, `cos`, `deg`, `exp`, `floor`, `fmod`, `log`, `max`, `min`, `pi`, `rad`, `random`, `randomseed`, `sin`, `sqrt`, `tan`, `type`, `ult` |
| table     | `concat`, `insert`, `move`, `pack`, `remove`, `sort`, `unpack`   |
| utf8      | `char`, `codepoint`, `codes`, `len`, `offset`                    |

> **Note:** The `os` and `debug` libraries are **not** loaded.

---

## Entering and Exiting the Lua REPL

```bash
# From the host machine:
flashpoint console

# Then at the Flashpoint prompt:
> lua
Lua REPL - type ':exit' to return.

lua> print("hello via UART")
hello via UART
lua> screen.text(10, 10, "Hello on screen!", color.WHITE, color.BLACK)
lua> dofile("/SCRIPTS/demo.lua")
lua> :exit

>
```

**REPL meta-commands** (not available inside scripts):

| Command  | Description                              |
|----------|------------------------------------------|
| `:exit`  | Return to the Flashpoint console         |
| `:quit`  | Alias for `:exit`                        |
| `:q`     | Alias for `:exit`                        |
| `:reset` | Destroy the Lua state and reinitialize   |
| Ctrl+C   | Cancel the current input line            |

---

## Example: Manual Bootrom Loading

```lua
-- Browse for scripts
local entries = fs.list("/SCRIPTS")
for _, e in ipairs(entries) do
    if not e.is_dir and e.name:match("%.lua$") then
        print("Found: " .. e.name)
    end
end

-- Load and run a script
if fs.exists("/SCRIPTS/my_bootrom.lua") then
    dofile("/SCRIPTS/my_bootrom.lua")
end

-- Or: load without executing, then call with arguments
local init = loadfile("/SCRIPTS/my_bootrom.lua")
if init then
    init("-- optional args")
end

-- Write a test script, then execute it
fs.write("/TEST/hello.lua", [[
screen.clear()
screen.text(10, 10, "Hello from SD!", color.GREEN, color.BLACK)
print("Script executed!")
]])
dofile("/TEST/hello.lua")
```
