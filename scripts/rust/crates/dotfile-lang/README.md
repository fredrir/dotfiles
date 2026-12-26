# dotfile-lang

The grammar behind every `.dotfile`. `dotfile`, `dotfmt`, its language server, `hwtune`, `sysinfo` and `doc-purge` all read through it.

```text
#- applies to
   every machine -#
{
  theme  = sexy-purple # a trailing comment
}

archie {
  gpu  = board#42 # attached hashes are text

  profiles {
    archie
    home
  }
}
```

| Rule | Value |
| --- | --- |
| Values | Always inside a block |
| Unnamed block `{ }` | Applies to all: every host, profile or language; outermost level only |
| Nesting | Any depth; each file decides which nested blocks it knows |
| `key = value` | One per line; the value runs to the end of the line, a comment, or the closing `}` |
| Lists | A block with one bare item per line |
| `#` | Comment to the end of the line, at the start of a word; `Mode#1` is text |
| `#-` … `-#` | Comment across lines; does not nest |
| Quotes | `"`, `'` or `` ` `` around a whole key, value or item, only when it would read differently bare; `\` escapes the quote and itself |
| Braces in text | `lib{a,b}` and `${HOME}` are text; `{` after a space or at the end of a line opens a block |
| `include`, `exclude`, `included_files`, `excluded_files` | Items are gitignore patterns: `=` and `{` are text |

| API | Use |
| --- | --- |
| `parse` | `Document` with nodes, comments and every error; `strict` keeps the first error |
| `value`, `key`, `item` | Text as it must be written, quoted only when needed |
| `edit::append`, `edit::removal` | Change one entry and leave the rest of the file alone |