-- Read only the draft on stdin. Do not source it, open its path or load user plugins.
local source = io.read("*a")
local parser = vim.treesitter.get_string_parser(source, "python")
local tree = parser:parse()[1]
local query = vim.treesitter.query.parse("python", [[
  (comment) @comment
  (string) @string
  (integer) @number
  (float) @number
  [(true) (false) (none)] @constant
  (function_definition name: (identifier) @definition)
  (class_definition name: (identifier) @definition)
  (call function: (identifier) @call)
  (call function: (attribute attribute: (identifier) @call))
  (decorator) @decorator
  (type (identifier) @type)
  ["def" "class" "return" "raise" "if" "elif" "else" "try" "except" "finally"
   "while" "for" "in" "import" "as" "from" "pass" "break" "continue" "yield"
   "with" "lambda" "assert" "global" "nonlocal" "del" "and" "or" "not" "is"
   "async" "await"] @keyword
]])
local spans = {}
for id, node in query:iter_captures(tree:root(), source) do
  local _, _, first = node:start()
  local _, _, last = node:end_()
  spans[#spans + 1] = {first, last, query.captures[id]}
  if #spans >= 12000 then break end
end
io.write(vim.json.encode(spans))
