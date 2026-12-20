; Highlight rules for device tree sources (.dts, .dtsi, .overlay).
;
; Based on the grammar's own queries/highlights.scm (tree-sitter-devicetree
; by Joel Spadin, MIT licence), with two changes:
; - its catch-all `(identifier) @variable` is left out: we have no colour
;   for plain variables, and it would take over every identifier, leaving
;   node names, labels and property names uncoloured;
; - strings, numbers, node names and macros get colours (our additions, at
;   the end).

[
    "/delete-node/"
    "/delete-property/"
    "/dts-v1/"
    "/incbin/"
    "/include/"
    "/memreserve/"
    "/omit-if-no-ref/"
    "#define"
    "#undef"
    "#include"
    "#if"
    "#elif"
    "#else"
    "#endif"
    "#ifdef"
    "#ifndef"
] @keyword

[
    "!"
    "~"
    "-"
    "+"
    "*"
    "/"
    "%"
    "||"
    "&&"
    "|"
    "^"
    "&"
    "=="
    "!="
    ">"
    ">="
    "<="
    ">"
    "<<"
    ">>"
] @operator

[
    ","
    ";"
] @punctuation.delimiter

[
    "("
    ")"
    "{"
    "}"
    "<"
    ">"
] @punctuation.bracket

(call_expression
    function: (identifier) @function)

(node
    label: (identifier) @label)

(property
    label: (identifier) @label)

(memory_reservation
    label: (identifier) @label)

(property
    name: (identifier) @property)


(unit_address) @tag

(reference) @constant

(comment) @comment

; ----- Our additions -----

(string_literal) @string
(system_lib_string) @string
(byte_string_literal) @string.special
(escape_sequence) @string.escape
(integer_literal) @number

; Node names (`cpus`, `i2c` in `i2c@40003000`) like types; their unit
; address is coloured by the grammar's rules (@tag).
(node name: (identifier) @type)

; `#define NAME value`: the macro name.
(preproc_def name: (identifier) @constant.macro)
(preproc_function_def name: (identifier) @function.macro)
(preproc_include path: (_) @string)
