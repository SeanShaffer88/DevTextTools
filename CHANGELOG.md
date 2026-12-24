# Changelog

## Unreleased

- Refresh README release links and add eight localized documentation-only quick guides.

## [0.9.0] - 2026-12-11

- Add a substitution cipher. You set a 26-letter key alphabet. A helper builds the key alphabet from a keyword.
- Add a TOML peek tool. It shows each table, each key, and each value type. It does not convert the file.
- Add a voltage divider calculator.
- Add cone, trapezoid, and box calculators.
- Add a concrete slab estimator. It reports volume and bags to buy.
- Add a concrete block wall estimator. It reports blocks to buy.
- Add file mode to the command line. Use `--in <file>` to read tool input from a file. Use `--out <file>` to save the result to a file. The write is atomic.
- Extend the file hash tool. It now adds SHA-512. It reads the file once, in chunks.

## [0.8.1] - 2026-11-28

- Run multiple text tools in order from the command line without opening the app.
- Preview matching files, then write replacements to a new copy without touching the originals.
- Connect local AI clients to the text tools without running a background service
  or giving them access to your files through DevTextTools.
