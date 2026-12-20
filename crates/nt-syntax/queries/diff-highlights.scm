; Highlight rules for diff/patch files (tree-sitter-diff grammar).
; Replaces the grammar's own rules so that added lines show green and
; removed lines red, as in every diff viewer.

[(addition) (new_file)] @diff.plus
[(deletion) (old_file)] @diff.minus

(commit) @constant
(location) @attribute
(command) @keyword
