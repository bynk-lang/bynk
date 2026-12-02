// Typed HTML (#3927, slice 7; typed-HTML §5.2 C9): the text of a JSON data block's value, safe as the
// body of `<script type="application/json">`. The value arrives as JSON text, and `<`, `>`, `&`,
// U+2028 and U+2029 can only occur inside a JSON string, where each has a `\u` form that reads back as the
// same character. So no `</script>`, `<!--` or entity can be written, and the text is still the same JSON.
export function __bynkJsonForHtml(json: string): string {
  return json.replace(/[<>&\u2028\u2029]/g, (c) => "\\u" + c.charCodeAt(0).toString(16).padStart(4, "0"));
}

