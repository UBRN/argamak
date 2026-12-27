# Third-party code

Code ported into this repository from permissively licensed projects. Dependencies built by Cargo are not listed
here; their licences come with their crates.

## Caruspex

- Project: https://github.com/SenseiIssei/Caruspex
- File: `crates/caruspex-link/src/ble_profile.rs`, commit `ffdb09a6bd`
- Ported into: `src/ble.rs` (the GATT profiles of known adapters and the rule that recognises an adapter by its name)
- Changes: only the listed characteristics of a profile count, with no fallback to other ones or to unknown services

```
MIT License

Copyright (c) 2026 SenseiIssei

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```
