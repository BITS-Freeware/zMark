;; A tier-2 component, written by hand, whose hooks give every answer the
;; world allows. Which one is chosen by the first byte of what a hook is
;; given, so a test reads as a document:
;;
;;   block-start      W opens a `box` over the whole line, C over two
;;                    columns, R over none of it, and H one that closes as
;;                    HTML; each carries `in`, the container kind it was
;;                    told. Any other line starts nothing, nor does R
;;                    inside a `box`, which would see its own line again.
;;   block-continue   A blank line and `.` close, E closes and takes the
;;                    line, K keeps the whole line, 2 keeps two columns,
;;                    and an indented line closes and takes the line. Any
;;                    other line is content.
;;   block-close      The HTML of a block that H opened, once: a line, with
;;                    its ending if the line that opened it was `Hn`.
;;   inline-trigger   By the byte after the trigger: x declines, l is
;;                    literal, n a node, k a delimiter whose kind is the
;;                    line itself, and any other a delimiter of kind `em`.
;;   inline-bracket   l is literal, n a `badge` over the content with `of`,
;;                    the content. Any other group declines.
;;   post-process     The text as it is.
;;   render           `<kind name=value>children</kind>`.
(component
  (core module $m
    (memory (export "mem") 4)
    (data (i32.const 16) "box")
    (data (i32.const 32) "in")
    (data (i32.const 48) "none")
    (data (i32.const 64) "em")
    (data (i32.const 80) "badge")
    (data (i32.const 96) "of")
    (data (i32.const 112) "<hr class=\"closed\" />\n")
    ;; The length of the HTML the open block closes as, or zero for none.
    (global $html (mut i32) (i32.const 0))
    ;; Where the next allocation and the next answer go, until the call
    ;; is over.
    (global $heap (mut i32) (i32.const 4096))
    (func (export "free") (param i32) (global.set $heap (i32.const 4096)))

    (func $realloc (export "realloc")
      (param $old i32) (param $old_size i32) (param $align i32) (param $size i32)
      (result i32)
      (local $at i32)
      (local.set $at (i32.and (i32.add (global.get $heap) (i32.const 7)) (i32.const -8)))
      (global.set $heap (i32.add (local.get $at) (local.get $size)))
      (local.get $at))
    ;; An answer of `size` bytes, all zero: none, a first case, or no text.
    (func $new (param $size i32) (result i32)
      (local $at i32)
      (local.set $at
        (call $realloc (i32.const 0) (i32.const 0) (i32.const 8) (local.get $size)))
      (memory.fill (local.get $at) (i32.const 0) (local.get $size))
      (local.get $at))
    ;; The byte at `at`, or zero past the end.
    (func $byte (param $text i32) (param $len i32) (param $at i32) (result i32)
      (if (result i32) (i32.lt_u (local.get $at) (local.get $len))
        (then (i32.load8_u (i32.add (local.get $text) (local.get $at))))
        (else (i32.const 0))))
    ;; Stores a string, or a list, as its address and length.
    (func $put (param $at i32) (param $text i32) (param $len i32)
      (i32.store (local.get $at) (local.get $text))
      (i32.store offset=4 (local.get $at) (local.get $len)))
    ;; A list of one attribute.
    (func $attr
      (param $name i32) (param $name_len i32) (param $value i32) (param $value_len i32)
      (result i32)
      (local $at i32)
      (local.set $at (call $new (i32.const 16)))
      (call $put (local.get $at) (local.get $name) (local.get $name_len))
      (call $put (i32.add (local.get $at) (i32.const 8))
        (local.get $value) (local.get $value_len))
      (local.get $at))
    ;; Writes text at the end of the heap, with no space in front.
    (func $write (param $text i32) (param $len i32)
      (memory.copy (global.get $heap) (local.get $text) (local.get $len))
      (global.set $heap (i32.add (global.get $heap) (local.get $len))))
    (func $write_byte (param $byte i32)
      (i32.store8 (global.get $heap) (local.get $byte))
      (global.set $heap (i32.add (global.get $heap) (i32.const 1))))

    ;; ok
    (func (export "init") (param i32 i32 i32 i32) (result i32)
      (call $new (i32.const 12)))

    (func $starts (param $first i32) (result i32)
      (i32.or
        (i32.or
          (i32.eq (local.get $first) (i32.const 0x57)) ;; W
          (i32.eq (local.get $first) (i32.const 0x43))) ;; C
        (i32.or
          (i32.eq (local.get $first) (i32.const 0x52)) ;; R
          (i32.eq (local.get $first) (i32.const 0x48))))) ;; H

    (func (export "block-start-look")
      (param $line i32) (param $len i32) (param $indented i32) (param $column i32)
      (result i32)
      (call $starts (call $byte (local.get $line) (local.get $len) (i32.const 0))))

    ;; option<start>: the tag at 0, the kind at 4, the attributes at 12, and
    ;; the consume's case at 20 and count at 24.
    (func (export "block-start")
      (param $line i32) (param $len i32) (param $indented i32) (param $column i32)
      (param $inside i32) (param $kind i32) (param $kind_len i32)
      (result i32)
      (local $at i32) (local $first i32)
      (local.set $first (call $byte (local.get $line) (local.get $len) (i32.const 0)))
      (local.set $at (call $new (i32.const 28)))
      (if (i32.eqz (call $starts (local.get $first)))
        (then (return (local.get $at))))
      (if (i32.and
            (i32.eq (local.get $first) (i32.const 0x52))
            (i32.eq (call $byte (local.get $kind) (local.get $kind_len) (i32.const 0))
              (i32.const 0x62))) ;; b
        (then (return (local.get $at))))
      (global.set $html (i32.const 0))
      (if (i32.eq (local.get $first) (i32.const 0x48))
        (then
          (global.set $html (i32.add (i32.const 21)
            (i32.eq (call $byte (local.get $line) (local.get $len) (i32.const 1))
              (i32.const 0x6e)))))) ;; n
      (if (i32.eqz (local.get $inside))
        (then
          (local.set $kind (i32.const 48))
          (local.set $kind_len (i32.const 4))))
      (i32.store (local.get $at) (i32.const 1))
      (call $put (i32.add (local.get $at) (i32.const 4)) (i32.const 16) (i32.const 3))
      (call $put (i32.add (local.get $at) (i32.const 12))
        (call $attr (i32.const 32) (i32.const 2) (local.get $kind) (local.get $kind_len))
        (i32.const 1))
      (if (i32.eq (local.get $first) (i32.const 0x43))
        (then
          (i32.store offset=20 (local.get $at) (i32.const 1))
          (i32.store offset=24 (local.get $at) (i32.const 2))))
      (if (i32.eq (local.get $first) (i32.const 0x52))
        (then (i32.store offset=20 (local.get $at) (i32.const 2))))
      (local.get $at))

    ;; option<continue-decision>: the tag at 0, the decision's case at 4,
    ;; and the consume's case at 8 and count at 12.
    (func (export "block-continue")
      (param $line i32) (param $len i32) (param $indented i32) (param $column i32)
      (param $blank i32)
      (result i32)
      (local $at i32) (local $first i32)
      (local.set $first (call $byte (local.get $line) (local.get $len) (i32.const 0)))
      (local.set $at (call $new (i32.const 16)))
      (if (i32.or (local.get $blank) (i32.eq (local.get $first) (i32.const 0x2e))) ;; .
        (then (return (local.get $at))))
      (i32.store (local.get $at) (i32.const 1))
      (if (i32.or (local.get $indented) (i32.eq (local.get $first) (i32.const 0x45))) ;; E
        (then
          (i32.store offset=4 (local.get $at) (i32.const 1))
          (return (local.get $at))))
      (if (i32.eq (local.get $first) (i32.const 0x4b)) ;; K
        (then (return (local.get $at))))
      (if (i32.eq (local.get $first) (i32.const 0x32)) ;; 2
        (then
          (i32.store offset=8 (local.get $at) (i32.const 1))
          (i32.store offset=12 (local.get $at) (i32.const 2))
          (return (local.get $at))))
      (i32.store offset=8 (local.get $at) (i32.const 2))
      (local.get $at))

    ;; option<rendered-block>: the tag at 0 and the HTML at 4.
    (func (export "block-close") (result i32)
      (local $at i32)
      (local.set $at (call $new (i32.const 12)))
      (if (global.get $html)
        (then
          (i32.store (local.get $at) (i32.const 1))
          (call $put (i32.add (local.get $at) (i32.const 4))
            (i32.const 112) (global.get $html))
          (global.set $html (i32.const 0))))
      (local.get $at))

    ;; option<inline-action>: the tag at 0, the case at 4, the kind at 8,
    ;; then a delimiter's end at 16, or a node's attributes at 16 and end
    ;; at 24.
    (func (export "inline-trigger")
      (param $line i32) (param $len i32) (param $pos i32)
      (result i32)
      (local $at i32) (local $next i32)
      (local.set $next (call $byte (local.get $line) (local.get $len)
        (i32.add (local.get $pos) (i32.const 1))))
      (local.set $at (call $new (i32.const 28)))
      (if (i32.eq (local.get $next) (i32.const 0x78)) ;; x
        (then (return (local.get $at))))
      (i32.store (local.get $at) (i32.const 1))
      (if (i32.eq (local.get $next) (i32.const 0x6c)) ;; l
        (then (return (local.get $at))))
      (if (i32.eq (local.get $next) (i32.const 0x6e)) ;; n
        (then
          (i32.store offset=4 (local.get $at) (i32.const 2))
          (call $put (i32.add (local.get $at) (i32.const 8)) (i32.const 80) (i32.const 5))
          (i32.store offset=24 (local.get $at) (local.get $len))
          (return (local.get $at))))
      (i32.store offset=4 (local.get $at) (i32.const 1))
      (call $put (i32.add (local.get $at) (i32.const 8)) (i32.const 64) (i32.const 2))
      (i32.store offset=16 (local.get $at) (i32.add (local.get $pos) (i32.const 1)))
      (if (i32.eq (local.get $next) (i32.const 0x6b)) ;; k
        (then
          (call $put (i32.add (local.get $at) (i32.const 8))
            (local.get $line) (local.get $len))))
      (local.get $at))

    (func (export "inline-bracket")
      (param $text i32) (param $len i32)
      (result i32)
      (local $at i32) (local $first i32)
      (local.set $first (call $byte (local.get $text) (local.get $len) (i32.const 0)))
      (local.set $at (call $new (i32.const 28)))
      (if (i32.eq (local.get $first) (i32.const 0x6c)) ;; l
        (then (i32.store (local.get $at) (i32.const 1))))
      (if (i32.eq (local.get $first) (i32.const 0x6e)) ;; n
        (then
          (i32.store (local.get $at) (i32.const 1))
          (i32.store offset=4 (local.get $at) (i32.const 2))
          (call $put (i32.add (local.get $at) (i32.const 8)) (i32.const 80) (i32.const 5))
          (call $put (i32.add (local.get $at) (i32.const 16))
            (call $attr (i32.const 96) (i32.const 2) (local.get $text) (local.get $len))
            (i32.const 1))
          (i32.store offset=24 (local.get $at) (local.get $len))))
      (local.get $at))

    (func (export "post-process") (param $text i32) (param $len i32) (result i32)
      (local $at i32)
      (local.set $at (call $new (i32.const 8)))
      (call $put (local.get $at) (local.get $text) (local.get $len))
      (local.get $at))

    (func (export "render")
      (param $kind i32) (param $kind_len i32) (param $attrs i32) (param $count i32)
      (param $children i32) (param $children_len i32)
      (result i32)
      (local $at i32) (local $from i32)
      (local.set $at (call $new (i32.const 12)))
      (local.set $from (global.get $heap))
      (call $write_byte (i32.const 0x3c)) ;; <
      (call $write (local.get $kind) (local.get $kind_len))
      (block $done
        (loop $next
          (br_if $done (i32.eqz (local.get $count)))
          (call $write_byte (i32.const 0x20))
          (call $write (i32.load (local.get $attrs)) (i32.load offset=4 (local.get $attrs)))
          (call $write_byte (i32.const 0x3d)) ;; =
          (call $write
            (i32.load offset=8 (local.get $attrs)) (i32.load offset=12 (local.get $attrs)))
          (local.set $attrs (i32.add (local.get $attrs) (i32.const 16)))
          (local.set $count (i32.sub (local.get $count) (i32.const 1)))
          (br $next)))
      (call $write_byte (i32.const 0x3e)) ;; >
      (call $write (local.get $children) (local.get $children_len))
      (call $write_byte (i32.const 0x3c))
      (call $write_byte (i32.const 0x2f))
      (call $write (local.get $kind) (local.get $kind_len))
      (call $write_byte (i32.const 0x3e))
      (call $put (i32.add (local.get $at) (i32.const 4))
        (local.get $from) (i32.sub (global.get $heap) (local.get $from)))
      (local.get $at)))
  (core instance $i (instantiate $m))
  (alias core export $i "mem" (core memory $mem))
  (alias core export $i "realloc" (core func $realloc))

  (type $kind-decl (record
    (field "kind" string) (field "container" bool)
    (field "inline-text" bool) (field "attrs" (list string))))
  (type $option-value (variant
    (case "string" string) (case "bool" bool) (case "f64" f64)))
  (type $consume (variant (case "whole-line") (case "columns" u32) (case "rest")))
  (type $start (record
    (field "kind" string) (field "attrs" (list (tuple string string)))
    (field "consume" $consume)))
  (type $continue-decision (variant (case "keep" $consume) (case "close-line")))
  (type $rendered-block (record (field "html" string)))
  (type $inline-node (record
    (field "kind" string) (field "attrs" (list (tuple string string))) (field "end" u32)))
  (type $inline-delimiter (record (field "kind" string) (field "end" u32)))
  (type $inline-action (variant
    (case "literal") (case "delimiter" $inline-delimiter) (case "node" $inline-node)))

  (func $init
    (param "kinds" (list $kind-decl)) (param "options" (list (tuple string $option-value)))
    (result (result (error string)))
    (canon lift (core func $i "init") (memory $mem) (realloc $realloc)
      (post-return (core func $i "free"))))
  (func $block-start-look
    (param "line" string) (param "indented" bool) (param "column" u32) (result bool)
    (canon lift (core func $i "block-start-look") (memory $mem) (realloc $realloc)
      (post-return (core func $i "free"))))
  (func $block-start
    (param "line" string) (param "indented" bool) (param "column" u32)
    (param "container-kind" (option string)) (result (option $start))
    (canon lift (core func $i "block-start") (memory $mem) (realloc $realloc)
      (post-return (core func $i "free"))))
  (func $block-continue
    (param "line" string) (param "indented" bool) (param "column" u32) (param "blank" bool)
    (result (option $continue-decision))
    (canon lift (core func $i "block-continue") (memory $mem) (realloc $realloc)
      (post-return (core func $i "free"))))
  (func $block-close (result (option $rendered-block))
    (canon lift (core func $i "block-close") (memory $mem) (realloc $realloc)
      (post-return (core func $i "free"))))
  (func $inline-trigger
    (param "line" string) (param "pos" u32) (result (option $inline-action))
    (canon lift (core func $i "inline-trigger") (memory $mem) (realloc $realloc)
      (post-return (core func $i "free"))))
  (func $inline-bracket (param "content" string) (result (option $inline-action))
    (canon lift (core func $i "inline-bracket") (memory $mem) (realloc $realloc)
      (post-return (core func $i "free"))))
  (func $post-process (param "text" string) (result string)
    (canon lift (core func $i "post-process") (memory $mem) (realloc $realloc)
      (post-return (core func $i "free"))))
  (func $render
    (param "kind" string) (param "attrs" (list (tuple string string)))
    (param "children" string) (result (result string (error string)))
    (canon lift (core func $i "render") (memory $mem) (realloc $realloc)
      (post-return (core func $i "free"))))

  (instance $hooks
    (export "kind-decl" (type $kind-decl))
    (export "option-value" (type $option-value))
    (export "consume" (type $consume))
    (export "start" (type $start))
    (export "continue-decision" (type $continue-decision))
    (export "rendered-block" (type $rendered-block))
    (export "inline-node" (type $inline-node))
    (export "inline-delimiter" (type $inline-delimiter))
    (export "inline-action" (type $inline-action))
    (export "init" (func $init))
    (export "block-start-look" (func $block-start-look))
    (export "block-start" (func $block-start))
    (export "block-continue" (func $block-continue))
    (export "block-close" (func $block-close))
    (export "inline-trigger" (func $inline-trigger))
    (export "inline-bracket" (func $inline-bracket))
    (export "post-process" (func $post-process))
    (export "render" (func $render)))
  (export "zmark:extension/hooks@1.0.0" (instance $hooks)))
