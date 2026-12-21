--[[
  Flashpoint Recovery Self-Test Suite
  ------------------------------------
  Exercises every documented fs.*, screen.*, color.*, and hw.* function
  from inside the Lua recovery REPL and reports PASS/FAIL/SKIP for each,
  both over UART (print) and on-screen (scrolling log).

  Usage: copy this file to the SD card at /TEST/selftest.lua, then from
  the console:

    > lua
    lua> dofile("/TEST/selftest.lua")

  Fully automated where possible. A few checks that require a human to
  confirm what actually happened on the hardware (color bar, LED cycle)
  wait up to 8s for SELECT/BACK, then auto-skip if nothing is pressed,
  so the suite still completes cleanly over a plain UART-only session.

  Returns a table: { pass = n, fail = n, skip = n, results = {...} }
]]

-- ---------------------------------------------------------------------
-- Layout / state
-- ---------------------------------------------------------------------

local W, H       = screen.width(), screen.height()
local HEADER_H   = 16
local LINE_H     = 10
local MAX_LINES  = math.max(1, math.floor((H - HEADER_H) / LINE_H))
local MAX_CHARS  = math.max(1, math.floor(W / 8))

local log_lines  = {}
local results    = {}
local n_pass, n_fail, n_skip = 0, 0, 0

-- ---------------------------------------------------------------------
-- Screen helpers
-- ---------------------------------------------------------------------

local function draw_header(title)
  screen.rect(0, 0, W, HEADER_H, color.BLUE)
  screen.text(4, 4, title, color.WHITE, color.BLUE)
end

local function redraw_log()
  screen.rect(0, HEADER_H, W, H - HEADER_H, color.BLACK)
  for i, line in ipairs(log_lines) do
    screen.text(2, HEADER_H + (i - 1) * LINE_H, line.text, line.color, color.BLACK)
  end
end

local function screen_log(text, c)
  if #text > MAX_CHARS then text = text:sub(1, MAX_CHARS) end
  table.insert(log_lines, { text = text, color = c or color.WHITE })
  if #log_lines > MAX_LINES then table.remove(log_lines, 1) end
  redraw_log()
end

-- ---------------------------------------------------------------------
-- Result recording
-- ---------------------------------------------------------------------

local function record(name, status, detail)
  if status == "PASS" then n_pass = n_pass + 1
  elseif status == "FAIL" then n_fail = n_fail + 1
  else n_skip = n_skip + 1 end

  table.insert(results, { name = name, status = status, detail = detail })
  print(string.format("[%-4s] %-32s %s", status, name, detail and tostring(detail) or ""))

  local c = color.YELLOW
  if status == "PASS" then c = color.GREEN elseif status == "FAIL" then c = color.RED end
  screen_log(string.format("[%s] %s", status, name), c)
end

-- Wait up to timeout_ms for select ("yes") / back ("no").
-- Returns true, false, or nil (timed out / no input available).
local function confirm(msg, timeout_ms)
  print(msg)
  local elapsed = 0
  while elapsed < timeout_ms do
    local e = event()
    if e == "select" then return true end
    if e == "back" then return false end
    sleep(50)
    elapsed = elapsed + 50
  end
  return nil
end

-- ---------------------------------------------------------------------
-- fs.* suite
-- ---------------------------------------------------------------------

local function test_fs()
  local dir     = "/TEST"
  local file    = "/TEST/SELFTEST.TXT" -- 8.3 only: embedded-sdmmc has no LFN
  local subdir  = "/TEST/SELFDIR"
  local marker  = tostring(math.random(100000, 999999))
  local content = "flashpoint-selftest-" .. marker

  if fs.is_dir(dir) then
    record("fs.mkdir(dir)", "SKIP", "already exists")
  else
    local ok, err = fs.mkdir(dir)
    record("fs.mkdir(dir)", ok and "PASS" or "FAIL", err)
  end

  local ok, err = fs.write(file, content)
  record("fs.write", ok and "PASS" or "FAIL", err)

  record("fs.exists(file)", fs.exists(file) == true and "PASS" or "FAIL")
  record("fs.is_dir(file)==false", fs.is_dir(file) == false and "PASS" or "FAIL")

  local sz, szerr = fs.size(file)
  record("fs.size", sz == #content and "PASS" or "FAIL",
    sz and (sz .. "/" .. #content .. " bytes") or tostring(szerr))

  local data, rderr = fs.read(file)
  record("fs.read", data == content and "PASS" or "FAIL",
    data and (#data .. " bytes") or tostring(rderr))

  local appended = "\nappended-line"
  local ok2, aerr = fs.append(file, appended)
  record("fs.append", ok2 and "PASS" or "FAIL", aerr)

  local data2 = fs.read(file)
  record("fs.append verify", data2 == (content .. appended) and "PASS" or "FAIL")

  if fs.is_dir(subdir) then
    record("fs.mkdir(subdir)", "SKIP", "already exists")
  else
    local ok3, derr = fs.mkdir(subdir)
    record("fs.mkdir(subdir)", ok3 and "PASS" or "FAIL", derr)
  end
  record("fs.is_dir(subdir)", fs.is_dir(subdir) == true and "PASS" or "FAIL")

  local list = fs.list(dir)
  local found_file, found_dir = false, false
  if list then
    for _, e in ipairs(list) do
      if e.name == "SELFTEST.TXT" and e.is_dir == false then found_file = true end
      if e.name == "SELFDIR" and e.is_dir == true then found_dir = true end
    end
  end
  record("fs.list finds file", found_file and "PASS" or "FAIL")
  record("fs.list finds dir", found_dir and "PASS" or "FAIL")

  local ok4, derr2 = fs.delete(file)
  record("fs.delete(file)", ok4 and "PASS" or "FAIL", derr2)
  record("fs.exists after delete", fs.exists(file) == false and "PASS" or "FAIL")

  pcall(fs.delete, subdir) -- best-effort; rmdir isn't documented
end

-- ---------------------------------------------------------------------
-- color.* suite
-- ---------------------------------------------------------------------

local function approx(a, b, tol) return math.abs(a - b) <= tol end

local function test_color()
  local samples = {
    { 255, 0, 0 }, { 0, 255, 0 }, { 0, 0, 255 },
    { 255, 255, 255 }, { 0, 0, 0 }, { 128, 64, 32 },
  }
  for _, s in ipairs(samples) do
    local r, g, b = s[1], s[2], s[3]
    local c = color.rgb(r, g, b)
    local dr, dg, db = color.r(c), color.g(c), color.b(c)
    -- RGB565: 5-bit R/B (~8 step), 6-bit G (~4 step) quantization
    local ok = approx(dr, r, 8) and approx(dg, g, 4) and approx(db, b, 8)
    record(string.format("color.rgb/r/g/b(%d,%d,%d)", r, g, b), ok and "PASS" or "FAIL",
      string.format("got (%d,%d,%d)", dr, dg, db))
  end

  local a = color.hex("#FF8000")
  local b = color.hex("FF8000")
  local c = color.hex(0xFF8000)
  local d = color.rgb(255, 128, 0)
  record("color.hex string forms agree", (a == b) and "PASS" or "FAIL")
  record("color.hex agrees with color.rgb", (a == c and a == d) and "PASS" or "FAIL",
    string.format("hex=%04X int=%04X rgb=%04X", a, c, d))

  local names = { "BLACK", "WHITE", "RED", "GREEN", "BLUE", "YELLOW", "CYAN", "MAGENTA", "ORANGE" }
  local ok_consts = true
  for _, n in ipairs(names) do
    if type(color[n]) ~= "number" then ok_consts = false end
  end
  record("color named constants present", ok_consts and "PASS" or "FAIL")
end

-- ---------------------------------------------------------------------
-- screen.* suite
-- ---------------------------------------------------------------------

local function test_display()
  record("screen.width/height", (type(W) == "number" and type(H) == "number" and W > 0 and H > 0) and "PASS" or "FAIL",
    W .. "x" .. H)

  local okp = pcall(screen.pixel, math.floor(W / 2), math.floor(H / 2), color.WHITE)
  record("screen.pixel", okp and "PASS" or "FAIL")

  local swatches = { color.RED, color.GREEN, color.BLUE, color.YELLOW, color.CYAN, color.MAGENTA, color.ORANGE, color.WHITE }
  local bw = math.max(1, math.floor(W / #swatches))
  local okr = pcall(function()
    for i, c in ipairs(swatches) do
      screen.rect((i - 1) * bw, HEADER_H, bw, 20, c)
    end
  end)
  record("screen.rect (color bar)", okr and "PASS" or "FAIL")

  local confirmed = confirm("Color bar showing 8 distinct colors? SELECT=yes BACK=no (8s)", 8000)
  redraw_log() -- clear the bar back out of the log area
  if confirmed == nil then
    record("visual color bar check", "SKIP", "no input within timeout")
  else
    record("visual color bar check", confirmed and "PASS" or "FAIL", "operator confirmed")
  end
end

-- ---------------------------------------------------------------------
-- hw.* suite
-- ---------------------------------------------------------------------

local function test_hw()
  local devs = hw.devices()
  record("hw.devices", (type(devs) == "table") and "PASS" or "FAIL", devs and (#devs .. " devices") or "nil")
  if devs then
    for _, d in ipairs(devs) do
      print(string.format("    - %-10s %s", d.type, d.name))
    end
  end

  local batt = hw.battery()
  record("hw.battery range", (type(batt) == "number" and batt >= 0 and batt <= 100) and "PASS" or "FAIL", tostring(batt))

  local sequence = { { 255, 0, 0, "RED" }, { 0, 255, 0, "GREEN" }, { 0, 0, 255, "BLUE" }, { 0, 0, 0, "OFF" } }
  local led_supported = true
  for _, s in ipairs(sequence) do
    local ok, err = hw.led(s[1], s[2], s[3])
    if ok then
      record("hw.led(" .. s[4] .. ")", "PASS")
      sleep(400)
    else
      led_supported = false
      record("hw.led(" .. s[4] .. ")", "SKIP", err or "not supported")
      break
    end
  end
  if led_supported then
    local confirmed = confirm("LED cycled RED/GREEN/BLUE/OFF correctly? SELECT=yes BACK=no (8s)", 8000)
    if confirmed == nil then
      record("visual LED check", "SKIP", "no input within timeout")
    else
      record("visual LED check", confirmed and "PASS" or "FAIL")
    end
  end

  print("Touch the screen now to test hw.touch() (10s)...")
  local touched, elapsed = false, 0
  while elapsed < 10000 do
    local x, y = hw.touch()
    if x then
      touched = true
      record("hw.touch", "PASS", string.format("(%d, %d)", x, y))
      break
    end
    if event() == "back" then break end
    sleep(100)
    elapsed = elapsed + 100
  end
  if not touched then
    record("hw.touch", "SKIP", "no touch detected in time")
  end
end

-- ---------------------------------------------------------------------
-- Runner
-- ---------------------------------------------------------------------

local function run_suite(name, fn)
  screen_log("== " .. name .. " ==", color.CYAN)
  print("== " .. name .. " ==")
  local ok, err = pcall(fn)
  if not ok then
    record(name .. " (suite)", "FAIL", "uncaught error: " .. tostring(err))
  end
end

draw_header("FLASHPOINT SELFTEST")
print("=======================================")
print(" Flashpoint recovery self-test starting")
print("=======================================")

run_suite("filesystem", test_fs)
run_suite("color",      test_color)
run_suite("display",    test_display)
run_suite("hardware",   test_hw)

local summary = string.format("DONE: %d pass, %d fail, %d skip", n_pass, n_fail, n_skip)
print("=======================================")
print(summary)
print("=======================================")

screen_log(summary, n_fail == 0 and color.GREEN or color.RED)
pcall(hw.led, n_fail == 0 and 0 or 255, n_fail == 0 and 255 or 0, 0)

return { pass = n_pass, fail = n_fail, skip = n_skip, results = results }