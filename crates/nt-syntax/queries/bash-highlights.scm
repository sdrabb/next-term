; Our additions to the Bash grammar's own rules, which leave out $1 and $@,
; `local` and its like, numbers, and most operators.

[
  "local"
  "declare"
  "typeset"
  "readonly"
  "unsetenv"
] @keyword

((command_name (word) @keyword)
  (#match? @keyword "^(return|exit|break|continue|source|\\.|eval|exec|set|shift|trap|shopt|alias|unalias)$"))

(special_variable_name) @variable.builtin
((variable_name) @variable.builtin (#match? @variable.builtin "^[0-9]+$"))

(number) @number
(test_operator) @operator
(ansi_c_string) @string
(regex) @string.special

[
  "||"
  "="
  "+="
  "=="
  "!="
  "=~"
  "!"
  "&"
  "|&"
  "<<<"
  "<<"
  "<<-"
  "&>"
  "&>>"
  ">&"
  "<&"
] @operator

[
  "[["
  "]]"
  "["
  "]"
  "(("
  "))"
  "("
  ")"
  "{"
  "}"
  ";;"
  ";"
] @punctuation

[ "${" "$(" ] @operator
