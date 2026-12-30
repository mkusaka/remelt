# Gregorian dates and ISO week dates

[The date comparison](../scripts/compat-date.sh) compiles a C++17 client
against the unmodified [date v3.0.3 headers](https://github.com/HowardHinnant/date/tree/v3.0.3).
Use Clang++ 19 on x86-64 Linux with mold, Cargo, rustc and Python 3.
The script verifies the archive digest before extraction. Set
`DATE_ARCHIVE` for offline use and `CLANGXX` for a versioned compiler.

```sh
scripts/compat-date.sh --all
```

The script compiles the same source natively and to textual LLVM IR,
defaulting to `-O2`. Select a level with `DATE_OPT=1`, `2`, `3`, `s` or `z`.
The frontend consumes Clang's complete IR. The interpreter and generated
Rust each run before and after Remelt optimization.

The client rejects invalid dates without writing to the output buffer.
For valid dates it returns signed days from 1970-01-01, then shifts the
date and reports the resulting Gregorian year, month and day, day of year,
leap flag, last day of the month, weekday and ISO week date. The client
converts both calendar representations back to the same day number.

The 13,312 inputs include every month end and first invalid day over the
400 years from 1800 to 2199. Eight offsets around New Year's Day exercise
ISO week-year changes each year. Python's `datetime` and `calendar`
independently check all 12,800 results in this interval. Another 512 inputs
cover years from -32000 through 32000, including year zero, invalid fields
and shifts of one Gregorian cycle in either direction. All cases compare
the return bits and every output byte, including untouched sentinels,
with native execution. Time zones, formatting and parsing are outside
this comparison.

## Qualified names

Clang represents the days-per-month array with elements of type
`%"class.date::day"`. In record type positions the parser recognizes
quoted `class.` and `struct.` names with two or more ASCII identifiers
separated by `::`. The complete name, including every qualifier, is
the layout key. This syntax does not extend to SSA names, function
symbols, escaped spellings or arbitrary quoted text.
