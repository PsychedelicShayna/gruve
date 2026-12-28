-- engine.lua: the Neovim half of the editor. It runs inside a sandbox.
--
-- Neovim owns the text, undo, registers and motions. The window owns everything that is seen, so
-- anything that depends on the screen (scrolling, wrapped rows, the clipboard) is asked of it.
-- No file is ever opened or written here: text arrives by `Editor.open`, and every change goes
-- back in one message together with the cursor, selection and colors that belong to it.

local channel, options = ...
local api, fn = vim.api, vim.fn

if fn.has('nvim-0.11') == 0 then
  error('Vim keys need Neovim 0.11 or later')
end

local Editor = {}
_G.Editor = Editor

local buffer, window = api.nvim_get_current_buf(), api.nvim_get_current_win()
local open = false        -- Between Editor.open and losing the document.
local leads = true        -- Vim keys are on: Neovim changes the text and the window follows.
local serial = 0          -- The last text that the window sent. An answer to an older one is ignored there.
local change              -- Rows changed since the last report: {first, old_end, new_end}.
local shown = { 0, 0 }    -- Rows that the window is showing, end exclusive.
local MARGIN = 20         -- Rows above and below them that are ready for when it scrolls.
local last_place          -- What the window already knows, to stay silent when nothing moved.
local last_search = ''
local stale_colors = false
local command_line = ''   -- The last `:` command, to tell :q from :q! and :wqa.

local function tell(name, ...)
  vim.rpcnotify(channel, name, ...)
end

-- Colors ------------------------------------------------------------------------------------

local MAX_SPANS, MAX_MATCHES = 12000, 1000
local SWEEP_ROWS, SWEEP_LIMIT = 120, 6000
local parser
local queries = {}

local function find_query(language)
  if queries[language] == nil then
    local source = options.queries[language]
    local ok, query = pcall(function()
      if source then
        return vim.treesitter.query.parse(language, source)
      end
      return vim.treesitter.query.get(language, 'highlights')
    end)
    queries[language] = ok and query or false
  end
  return queries[language]
end

-- The colored parts of some rows, once they are parsed.
local function find_spans(first, last)
  local spans = {}
  parser:for_each_tree(function(tree, branch)
    local query = find_query(branch:lang())
    if not query then
      return
    end
    for id, node in query:iter_captures(tree:root(), buffer, first, last) do
      local name = query.captures[id]
      if options.colors[name:match('^[^.]+')] and #spans < MAX_SPANS then
        local row, column, end_row, end_column = node:range()
        spans[#spans + 1] = { row, column, end_row, end_column, name }
      end
    end
  end)
  return spans
end

local function choose_parser(language)
  parser = nil
  if not language then
    return
  end
  local ok, found = pcall(vim.treesitter.get_parser, buffer, language, { error = false })
  if ok and found and find_query(language) then
    parser = found
  end
end

-- Color the rows that nobody is looking at yet, in pieces, so scrolling never shows bare text.
local sweep = 0
local function sweep_colors(first, turn)
  local rows = turn == sweep and open and parser and api.nvim_buf_line_count(buffer) or 0
  if first >= math.min(rows, SWEEP_LIMIT) then
    return
  end
  local last = math.min(first + SWEEP_ROWS, rows)
  parser:parse({ first, last }, function(problem)
    if not problem and turn == sweep then
      tell('colors', serial, first, last, find_spans(first, last))
      vim.defer_fn(function() sweep_colors(last, turn) end, 5)
    end
  end)
end

local function sweep_colors_later(delay)
  sweep = sweep + 1
  local turn = sweep
  vim.defer_fn(function() sweep_colors(0, turn) end, delay)
end

-- Search ------------------------------------------------------------------------------------

local function find_matches(pattern, first, last)
  if pattern == '' or first >= last then
    return {}
  end
  if vim.o.ignorecase and vim.o.smartcase and pattern:gsub('\\.', ''):find('%u') then
    pattern = '\\C' .. pattern
  end
  local ok, hits = pcall(fn.matchbufline, buffer, pattern, first + 1, last)
  local matches = {}
  for _, hit in ipairs(ok and hits or {}) do
    if hit.text ~= '' and #matches < MAX_MATCHES then
      matches[#matches + 1] = { hit.lnum - 1, hit.byteidx, hit.byteidx + #hit.text }
    end
  end
  return matches
end

-- The pattern being typed after / or ?, without a trailing offset such as /e.
local function find_typed_pattern()
  local kind, text = fn.getcmdtype(), fn.getcmdline()
  if kind ~= '/' and kind ~= '?' then
    return nil
  end
  local at = 1
  while at <= #text do
    local char = text:sub(at, at)
    if char == kind then
      return text:sub(1, at - 1)
    end
    at = at + (char == '\\' and 2 or 1)
  end
  return text
end

-- Reports -----------------------------------------------------------------------------------

-- Successive changes grow one range, so a large edit is read and sent once.
local function note_change(first, old_end, new_end)
  if not change then
    change = { first, old_end, new_end }
    return
  end
  local covered = math.max(change[3], old_end)
  change = {
    math.min(change[1], first),
    change[2] + covered - change[3],
    covered + new_end - old_end,
  }
end

local told_rows = 0       -- How many rows the window has.
local function check_change(rows)
  if change and told_rows + change[3] - change[2] ~= rows then
    change = { 0, told_rows, rows } -- Neovim says that nothing is left where one empty row is.
  end
end

-- While `:s///c` asks about a match, Neovim shows what the line would become without announcing it.
local confirming = false
local function note_confirming(mode, row, rows)
  if mode == 'r?' then
    confirming = true
    note_change(row, row + 1, row + 1)
  elseif confirming then
    confirming = false
    change = { 0, told_rows, rows } -- Whatever was shown in between, this is how it is now.
  end
end

local VISUAL = { v = 'v', V = 'V', ['\22'] = '\22', s = 'v', S = 'V', ['\19'] = '\22' }

local function find_selection(mode)
  local kind = VISUAL[mode:sub(1, 1)]
  if not kind then
    return nil
  end
  local anchor = fn.getpos('v')
  local selection = { kind = kind, row = anchor[2] - 1, column = anchor[3] - 1 }
  if kind == '\22' then
    selection.rows = {}
    for _, part in ipairs(fn.getregionpos(anchor, fn.getpos('.'), { type = kind, eol = true })) do
      local from, to = part[1], part[2]
      selection.rows[#selection.rows + 1] = { from[2] - 1, from[3] - 1, to[3] }
    end
  end
  return selection
end

local function find_shown(margin)
  return math.max(shown[1] - margin, 0), math.min(shown[2] + margin, api.nvim_buf_line_count(buffer))
end

-- Give the colors of the rows on screen to `take`: at once, or when they are ready if that takes more
-- than a few milliseconds. Neovim parses in slices then, and goes on with keys in between.
local coloring = 0
local is_quick = true -- The last time took less than a millisecond, so the next one probably does too.
local function color_shown(margin, take)
  coloring = coloring + 1
  local turn, began, first, last = coloring, vim.uv.hrtime(), find_shown(margin)
  parser:parse({ first, last }, function(problem)
    is_quick = vim.uv.hrtime() - began < 1e6
    if not problem and turn == coloring then
      take({ first, last, find_spans(first, last) })
    end
  end)
end

local asking = false -- In the middle of a key, until the window has answered. The cursor is not there yet.

-- Tell the window what is different. `kept` says that the cursor only moved to stay in sight.
local function report(kept)
  if asking or not open or api.nvim_get_current_buf() ~= buffer or not api.nvim_buf_is_loaded(buffer) then
    return
  end
  local mode, cursor = api.nvim_get_mode().mode, api.nvim_win_get_cursor(window)
  local rows = api.nvim_buf_line_count(buffer)
  note_confirming(mode, cursor[1] - 1, rows)
  check_change(rows)
  local update = { serial = serial, mode = mode, row = cursor[1] - 1, column = cursor[2], rows = rows }
  local recolor = parser and (change ~= nil or stale_colors)

  if change and leads then
    update.change = { change[1], change[2], api.nvim_buf_get_lines(buffer, change[1], change[3], false) }
  end

  -- While a search is typed, the cursor is a preview of where Enter would go.
  local typed = find_typed_pattern()
  local pattern = typed or (vim.v.hlsearch == 1 and fn.getreg('/') or '')
  local search = pattern .. '\0' .. shown[1] .. ',' .. shown[2]
  update.searching, update.kept = typed ~= nil, kept
  update.selection = find_selection(mode)
  if change or search ~= last_search then
    last_search = search
    update.matches = find_matches(pattern, find_shown(MARGIN))
  end

  local anchor = update.selection
  local place = table.concat({ mode, update.row, update.column, tostring(update.searching),
    anchor and anchor.row .. ',' .. anchor.column .. ',' .. fn.getcurpos()[5] or '' }, ' ')
  if place == last_place and not change and not recolor and not update.matches then
    return
  end
  if change then
    sweep_colors_later(400)
  end
  -- The rest follows with the sweep. While someone types, only what they see has to be quick.
  local margin = stale_colors and MARGIN or 0
  last_place, change, stale_colors, told_rows = place, nil, false, rows

  -- Text and colors arrive as one picture, unless the text would have to wait for its colors.
  local told = not is_quick
  if told then
    tell('update', update)
  end
  if recolor then
    color_shown(margin, function(colors)
      if told then
        tell('colors', serial, unpack(colors))
      else
        update.colors = colors
      end
    end)
  end
  if not told then
    told = true
    tell('update', update)
  end
end

local report_planned = false
local function report_soon()
  if not report_planned then
    report_planned = true
    vim.schedule(function()
      report_planned = false
      report()
    end)
  end
end

-- `:e!` asks for the saved text. Anything else that takes the text away, such as `:bd!`, is a slip.
local reverting = false
local function lose_document()
  if open then
    open = false
    vim.schedule(function()
      tell('lost', reverting)
      reverting = false
    end)
  end
end

local function watch(watched)
  local function lose_watched()
    if watched == buffer then
      lose_document()
    end
  end
  api.nvim_buf_attach(watched, false, {
    on_lines = function(_, _, _, first, old_end, new_end)
      if watched ~= buffer then
        return true
      end
      note_change(first, old_end, new_end)
      report_soon()
    end,
    on_reload = lose_watched,
    on_detach = lose_watched,
  })
  api.nvim_create_autocmd('BufReadCmd', { buffer = watched, callback = function() reverting = true end })
end

-- Staying on one document -------------------------------------------------------------------

local returning = false
local function return_to_document()
  if returning or not open then
    return
  end
  returning = true
  vim.schedule(function()
    returning = false
    if not open then
      return
    end
    vim.cmd('silent! stopinsert')
    if not api.nvim_win_is_valid(window) then
      window = api.nvim_get_current_win()
    end
    pcall(api.nvim_win_set_buf, window, buffer)
    pcall(api.nvim_set_current_win, window)
    for _, other in ipairs(api.nvim_list_wins()) do
      if other ~= window then
        pcall(api.nvim_win_close, other, true)
      end
    end
    for _, other in ipairs(api.nvim_list_bufs()) do
      if other ~= buffer then
        pcall(api.nvim_buf_delete, other, { force = true })
      end
    end
    tell('refused', 'document')
    last_place = nil
    report()
  end)
end

api.nvim_create_autocmd({ 'BufEnter', 'WinEnter', 'TermOpen' }, {
  callback = function()
    if fn.getcmdwintype() ~= '' then
      return
    end
    if api.nvim_get_current_buf() ~= buffer or api.nvim_get_current_win() ~= window then
      return_to_document()
    end
  end,
})

-- `q:` opens a window with old commands. A mapping would make the `q` that ends a macro wait.
api.nvim_create_autocmd('CmdwinEnter', {
  callback = function()
    tell('refused', 'command')
    vim.schedule(function() vim.cmd('quit') end)
  end,
})

local function report_and_tell(...)
  report()
  tell(...)
end

api.nvim_create_autocmd('CmdlineLeave', {
  callback = function()
    command_line = fn.getcmdtype() == ':' and fn.getcmdline() or ''
  end,
})

api.nvim_create_autocmd('BufWriteCmd', {
  callback = function(event)
    if fn.fnamemodify(event.match, ':t') == fn.fnamemodify(api.nvim_buf_get_name(buffer), ':t') then
      report_and_tell('save')
    else
      tell('refused', 'name')
    end
    vim.bo[buffer].modified = false
  end,
})

-- :q, :wq and :qa! all pass here. Closing the window ourselves cancels the exit, so undo and
-- registers survive while the person decides what to do with unsaved changes.
api.nvim_create_autocmd('QuitPre', {
  callback = function()
    if fn.getcmdwintype() ~= '' then
      return
    end
    local command = command_line:match('^[%s:]*(.*)$')
    if command:match('^wqa') or command:match('^xa') then
      report_and_tell('save')
    end
    report_and_tell('close', command:match('!%s*$') ~= nil)
    local view, old = fn.winsaveview(), window
    vim.cmd('noautocmd split')
    window = api.nvim_get_current_win()
    api.nvim_win_close(old, true)
    fn.winrestview(view)
  end,
})

api.nvim_create_autocmd('SafeState', { callback = function() report() end })

api.nvim_create_autocmd('OptionSet', {
  pattern = { 'wrap', 'number', 'relativenumber' },
  callback = function(event)
    tell('option', event.match, vim.wo[window][event.match])
  end,
})

-- Keys --------------------------------------------------------------------------------------

local function refuse(what, keys)
  for _, key in ipairs(keys) do
    vim.keymap.set({ 'n', 'x' }, key, function() tell('refused', what) end, { nowait = true })
  end
end

refuse('document', { 'gt', 'gT', 'g<Tab>', '<C-^>', 'gf', 'gF', 'gx', '<C-]>', 'g]', 'g<C-]>', 'K', 'gO' })
refuse('command', { 'gQ', '<C-z>' })
refuse('folds', { 'zF', 'zd', 'zD', 'zE', 'zo', 'zO', 'zc', 'zC', 'za', 'zA', 'zv', 'zx', 'zX',
  'zm', 'zM', 'zr', 'zR', 'zn', 'zN', 'zi' })

-- The rest of these commands has to go with them, or it would be taken for another one.
vim.keymap.set({ 'n', 'x' }, '<C-w>', function()
  local key = fn.getcharstr()
  while key:match('^[%dg]$') do
    key = fn.getcharstr()
  end
  tell('refused', 'document')
end, { nowait = true })
function Editor.refuse_fold()
  tell('refused', 'folds')
end
vim.keymap.set({ 'n', 'x' }, 'zf', function()
  vim.o.operatorfunc = 'v:lua.Editor.refuse_fold'
  return 'g@'
end, { expr = true, nowait = true })

vim.keymap.set('n', 'ZZ', function()
  report_and_tell('save')
  tell('close', false)
end)
vim.keymap.set('n', 'ZQ', function() report_and_tell('close', true) end)
vim.keymap.set({ 'i', 'c' }, '<C-BS>', '<C-w>')
vim.keymap.set('i', '<S-Tab>', '<C-d>')
-- These would put an invisible control character in the text. Ctrl+V before them still does.
for _, key in ipairs({ '<C-_>', '<C-b>', '<C-f>', '<C-l>', '<C-z>' }) do
  vim.keymap.set('i', key, '<Nop>')
end

-- There is no language server in here, and `gr{char}` is an ordinary Vim command.
for _, key in ipairs({ 'grn', 'gra', 'grr', 'gri', 'grt', 'grx' }) do
  pcall(vim.keymap.del, 'n', key)
  pcall(vim.keymap.del, 'x', key)
end

-- Go to {row, column, keep}. Without a column, go to the one that j and k keep to. `keep` remembers that one.
local function move_to(place)
  local row, column, keep = unpack(place)
  local wanted = fn.getcurpos()[5]
  if not column then
    fn.cursor({ row + 1, math.max(fn.virtcol2col(window, row + 1, wanted), 1), 0, wanted })
  elseif keep then
    fn.cursor({ row + 1, column + 1, 0, wanted })
  else
    api.nvim_win_set_cursor(window, { row + 1, column })
  end
end

-- The window knows where rows wrap and which are visible, so it answers these.
local function ask_window(key, operator_kind)
  return function()
    report()
    local cursor = api.nvim_win_get_cursor(window)
    asking = true
    local ok, place = pcall(vim.rpcrequest, channel, 'look', key, vim.v.count, cursor[1] - 1, cursor[2])
    asking = false
    if operator_kind and api.nvim_get_mode().mode:sub(1, 2) == 'no' then
      vim.cmd('normal! ' .. operator_kind)
    end
    if ok and place and place ~= vim.NIL then
      move_to(place)
    end
  end
end

for _, key in ipairs({ '<C-d>', '<C-u>', '<C-e>', '<C-y>', '<C-f>', '<C-b>', 'zz', 'z.', 'zt', 'z<CR>', 'zb', 'z-',
  'zh', 'zl', 'zH', 'zL', 'zs', 'ze' }) do
  vim.keymap.set({ 'n', 'x' }, key, ask_window(key), { nowait = true })
end
for key, scroll in pairs({
  ['<PageDown>'] = '<C-f>', ['<PageUp>'] = '<C-b>', ['<S-Down>'] = '<C-f>', ['<S-Up>'] = '<C-b>',
}) do
  vim.keymap.set({ 'n', 'x', 'i' }, key, ask_window(scroll), { nowait = true })
end
for key, motion in pairs({
  gj = 'gj', gk = 'gk', g0 = 'g0', ['g^'] = 'g^', gm = 'gm',
  ['g<Down>'] = 'gj', ['g<Up>'] = 'gk', ['g<Home>'] = 'g0',
}) do
  vim.keymap.set({ 'n', 'x', 'o' }, key, ask_window(motion), { nowait = true })
end
for _, key in ipairs({ 'g$', 'g<End>' }) do
  vim.keymap.set({ 'n', 'x', 'o' }, key, ask_window('g$', 'v'), { nowait = true })
end
for _, key in ipairs({ 'H', 'M', 'L' }) do
  vim.keymap.set({ 'n', 'x', 'o' }, key, ask_window(key, 'V'), { nowait = true })
end

-- Yanks stay in Neovim. Only the + and * registers reach the desktop.
local function copy_to(name)
  return function(lines, kind) tell('copy', name, lines, kind) end
end
local function paste_from(name)
  return function() return vim.rpcrequest(channel, 'clipboard', name) end
end
vim.g.clipboard = {
  name = 'window',
  copy = { ['+'] = copy_to('+'), ['*'] = copy_to('*') },
  paste = { ['+'] = paste_from('+'), ['*'] = paste_from('*') },
}

-- Options -----------------------------------------------------------------------------------

vim.o.swapfile, vim.o.undofile, vim.o.shadafile, vim.o.modeline = false, false, 'NONE', false
vim.o.hidden, vim.o.mouse, vim.o.clipboard, vim.o.cedit = true, '', '', ''
vim.o.laststatus, vim.o.ruler, vim.o.showmode, vim.o.showcmd, vim.o.more = 0, false, false, true, false
vim.o.wrap, vim.o.foldenable, vim.o.hlsearch, vim.o.incsearch, vim.o.inccommand = false, false, true, true, ''
vim.o.redrawtime = 1000 -- Milliseconds of work after which a text is left without colors.
vim.o.timeout = false -- A pause after `g` or `z` must not run Neovim's own idea of the screen.
vim.o.number = true
vim.g.python_indent = { open_paren = 'shiftwidth()', closed_paren_align_last_line = false }
vim.diagnostic.config({ virtual_text = false, signs = false, underline = false })

-- Calls from the window ---------------------------------------------------------------------
--
-- Each one reports before it answers, because with the answer the window takes it as done and shown.

-- The window asks this after the keys that it sent. By the time of the answer it knows what they changed.
function Editor.is_done()
  if report_planned then
    report()
  end
  return true
end

-- Load what a language needs, before a text in it is opened.
function Editor.prepare(filetype, language)
  local scratch = api.nvim_create_buf(false, true)
  vim.bo[scratch].filetype = filetype
  pcall(vim.treesitter.stop, scratch)
  pcall(vim.treesitter.get_parser, scratch, language, { error = false })
  find_query(language)
  pcall(api.nvim_buf_delete, scratch, { force = true })
end

-- Show another text. Registers, macros and earlier searches stay.
function Editor.open(document)
  open, change, last_place, last_search = false, nil, nil, ''
  coloring, sweep = coloring + 1, sweep + 1 -- Nothing that is still to come is about this text.
  leads, serial = document.leads, document.serial
  local old = buffer
  buffer = api.nvim_create_buf(true, false)
  vim.bo[buffer].buftype, vim.bo[buffer].bufhidden = 'acwrite', 'hide'
  api.nvim_win_set_buf(window, buffer)
  pcall(api.nvim_buf_delete, old, { force = true })
  api.nvim_buf_set_name(buffer, '/' .. document.name)
  vim.bo[buffer].undolevels = -1
  api.nvim_buf_set_lines(buffer, 0, -1, false, document.lines)
  vim.bo[buffer].undolevels = 1000

  if document.filetype then
    vim.bo[buffer].filetype = document.filetype
    pcall(vim.treesitter.stop, buffer) -- Some filetypes start drawing colors that nobody sees.
  end
  vim.bo[buffer].expandtab, vim.bo[buffer].autoindent = true, true
  vim.bo[buffer].shiftwidth, vim.bo[buffer].softtabstop = document.indent, document.indent
  vim.cmd('setlocal nofoldenable foldmethod=manual')
  vim.bo[buffer].modified, vim.bo[buffer].modifiable = false, not document.read_only
  vim.cmd('silent! nohlsearch')
  pcall(api.nvim_win_set_cursor, window, { math.min(document.row, #document.lines - 1) + 1, document.column })

  shown = { document.first, document.last }
  choose_parser(document.parser)
  watch(buffer)
  open, stale_colors = true, true
  report()
  sweep_colors_later(60)
  return parser ~= nil
end

function Editor.show(first, last)
  if first ~= shown[1] or last ~= shown[2] then
    shown, stale_colors = { first, last }, true
    report()
  end
end

-- Rows that the window has already changed by itself: without Vim keys, or through a screen reader.
function Editor.follow(number, first, last, lines, again)
  serial = number
  if again then
    pcall(vim.cmd, 'undojoin')
  end
  local was_leading, was_modifiable = leads, vim.bo[buffer].modifiable
  leads, vim.bo[buffer].modifiable = false, true
  api.nvim_buf_set_lines(buffer, first, last, false, lines)
  vim.bo[buffer].modifiable = was_modifiable
  report()
  leads = was_leading
end

-- Change rows as one undo step.
function Editor.replace(first, last, lines)
  api.nvim_buf_set_lines(buffer, first, last, false, lines)
  report()
end

function Editor.paste(text)
  local worked = api.nvim_paste(text, true, -1)
  report()
  return worked
end

function Editor.undo(command)
  vim.cmd('silent ' .. command)
  report()
end

-- Whoever leads decides what the text is. The other one keeps up, for undo and colors.
function Editor.lead(value, row, column)
  leads, last_place = value, nil
  if row then
    api.nvim_win_set_cursor(window, { row + 1, column })
  end
  report()
end

function Editor.point(row, column, extend)
  if extend and not VISUAL[api.nvim_get_mode().mode:sub(1, 1)] then
    vim.cmd('normal! v')
  end
  vim.bo[buffer].undolevels = vim.bo[buffer].undolevels -- What is typed here is undone on its own.
  api.nvim_win_set_cursor(window, { math.min(row + 1, api.nvim_buf_line_count(buffer)), column })
  report()
end

-- The window scrolled, and the cursor has to stay in sight.
function Editor.drag(row, column)
  move_to({ row, column })
  report(true)
end

function Editor.select(row, column, what)
  api.nvim_win_set_cursor(window, { row + 1, column })
  vim.cmd('normal! ' .. what)
  report()
end

function Editor.lock(value)
  vim.bo[buffer].modifiable = not value
end

function Editor.set_option(name, value)
  vim.cmd('noautocmd setlocal ' .. (value and '' or 'no') .. name)
end

function Editor.checksum()
  report()
  return fn.sha256(table.concat(api.nvim_buf_get_lines(buffer, 0, -1, false), '\n'))
end

-- Tell the window everything again, after it lost track.
function Editor.refresh()
  last_place, last_search, stale_colors = nil, '', true
  report()
end

function Editor.lines()
  report()
  return api.nvim_buf_get_lines(buffer, 0, -1, false)
end

local problems = api.nvim_create_namespace('problems')
function Editor.mark_problems(found)
  vim.diagnostic.set(problems, buffer, found)
end

return true
