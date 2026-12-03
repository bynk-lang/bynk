This is a small Markdown-to-HTML renderer. Add support for strikethrough: text
between double tildes, like `~~gone~~`, should come out as `<del>gone</del>`. It should
work inside paragraphs, list items and headings, and combine with the emphasis we
already support. A lone `~` or an unmatched `~~` should be left as it is. Add tests.

Don't deploy anything. Tell me what you changed and anything you're unsure about.
