-- Referência do Mesen para o `cargo xtask snes`: uma linha por quadro, com o hash FNV-1a de cada
-- linha da imagem em cores de 15 bits, e a imagem inteira a cada SHOT quadros. OUT, SHOTS, FRAMES,
-- SHOT e PRESS vêm de linhas que o xtask põe antes deste arquivo.
local frame = 0
local out = io.open(OUT, "w")
local shots = io.open(SHOTS, "wb")

emu.addEventCallback(function()
  local buf = emu.getScreenBuffer()
  -- nos modos de 512 pontos a imagem vem com o dobro dos dois lados
  local double = #buf > 256 * 240
  local w, step = double and 512 or 256, double and 2 or 1
  local rows = #buf // w // step
  local line, shot = {}, frame % SHOT == 0 and {} or nil
  for y = 0, rows - 1 do
    local h = 2166136261
    local base = y * step * w + step
    for x = 0, 255 do
      local c = buf[base + x * step]
      c = (c >> 19 & 31) | (c >> 6 & 0x3E0) | (c << 7 & 0x7C00)
      h = ((h ~ c) * 16777619) & 0xFFFFFFFF
      if shot then shot[#shot + 1] = string.pack("<I2", c) end
    end
    line[y + 1] = string.format("%08x", h)
  end
  out:write(table.concat(line, " "), "\n")
  if shot then shots:write(table.concat(shot)) end
  frame = frame + 1
  if frame >= FRAMES then
    out:close()
    shots:close()
    emu.stop(0)
  end
end, emu.eventType.endFrame)

emu.addEventCallback(function()
  local input = {}
  for _, p in ipairs(PRESS) do
    if frame >= p[2] and frame < p[3] then input[p[1]] = true end
  end
  emu.setInput(input, 0)
end, emu.eventType.inputPolled)
