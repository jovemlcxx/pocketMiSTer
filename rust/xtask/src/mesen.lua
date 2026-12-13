-- Referência do Mesen para o `cargo xtask mesen`: uma linha por quadro, com o hash FNV-1a da RAM
-- (sem a pilha) e o de cada linha da imagem, em índices de cor. OUT, FRAMES e PRESS vêm de linhas
-- que o xtask põe antes deste arquivo.
local frame = 0
local out = io.open(OUT, "w")

emu.addEventCallback(function()
  local buf = emu.getScreenBuffer()
  if #buf ~= 256 * 240 then
    out:write("imagem com ", #buf, " pontos\n")
    out:close()
    emu.stop(1)
    return
  end
  local h = 2166136261
  for i = 0, 0x7FF do
    if i < 0x100 or i >= 0x200 then
      h = ((h ~ emu.read(i, emu.memType.nesInternalRam)) * 16777619) & 0xFFFFFFFF
    end
  end
  local line = { string.format("%08x", h) }
  for y = 0, 239 do
    h = 2166136261
    for i = y * 256 + 1, y * 256 + 256 do
      h = ((h ~ (buf[i] & 0x3F)) * 16777619) & 0xFFFFFFFF
    end
    line[y + 2] = string.format("%08x", h)
  end
  out:write(table.concat(line, " "), "\n")
  frame = frame + 1
  if frame >= FRAMES then
    out:close()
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
