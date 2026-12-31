; Colors for Python. Neovim finds the parser on the system, but brings no colors for it.
; A name later in the text, or lower in this file, wins over the one that surrounds it.

(comment) @comment

(string) @string
(escape_sequence) @string.escape
(interpolation) @none

[(integer) (float)] @number
[(true) (false) (none) (ellipsis)] @constant

((identifier) @constant
  (#match? @constant "^[A-Z][A-Z0-9_]+$"))

((identifier) @variable.builtin
  (#any-of? @variable.builtin "self" "cls"))

(function_definition name: (identifier) @function)
(class_definition name: (identifier) @function)
(call function: (identifier) @function.call)
(call function: (attribute attribute: (identifier) @function.call))
(keyword_argument name: (identifier) @property)

(type) @type
(decorator) @attribute

[
  "and" "as" "assert" "async" "await" "break" "case" "class" "continue" "def" "del" "elif" "else"
  "except" "finally" "for" "from" "global" "if" "import" "in" "is" "is not" "lambda" "match"
  "nonlocal" "not" "not in" "or" "pass" "raise" "return" "try" "while" "with" "yield"
] @keyword

(type_alias_statement "type" @keyword)
