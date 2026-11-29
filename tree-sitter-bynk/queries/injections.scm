; #2958: a multi-line string's language tag (`"""sql`, `r"""regex`) names the
; language of its body. The body is injected as that language; interpolation
; holes and escapes are children of the body, so they are left out of the
; injected text. A tag no editor knows is a plain string.
; Doc-block contents are plain text.

((string_literal
   (string_tag) @injection.language
   (string_body) @injection.content))

((raw_string
   (string_tag) @injection.language
   (raw_string_body) @injection.content))

; #3927 (typed HTML, slice 5): the markup of an `html"…"` or `html"""…"""` fragment is HTML. The
; holes and escapes are children of the fragment, so they are left out of the injected text, and
; `injection.combined` joins the runs of markup between them into one document, so an element
; opened before a hole and closed after it is one tree.
((html_string
   (html_text) @injection.content)
 (#set! injection.language "html")
 (#set! injection.combined))

((html_string
   (string_body) @injection.content)
 (#set! injection.language "html")
 (#set! injection.combined))
