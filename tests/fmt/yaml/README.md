# YAML test cases

`tests/fmt/yaml.sh` runs these against rjq.

- `read/*.yaml`: inputs for `rjq --from yaml -c .`. The four-character names (and `XXXX_NN` for
  multi-case tests) are every `in.yaml` of the yaml-test-suite data branch, commit
  6ad3d2c62885d82fc349026c136ef560838fdf3d, including the cases that must fail. `x-*.yaml` are
  rjq's own edge cases.
- `read.expected`: for each case, `== name exit-code`, then stdout, then stderr, as jaq 3.2 prints
  them. Where jaq prints something that isn't JSON (non-string keys, byte strings) or where rjq
  differs on purpose (`x-block-doc-start`, `x-bom`, `x-flow-long-two-errors`), the line is rjq's, checked by hand against
  the "Differences from jaq 3.2" section of COMPAT.md.
- `write/values.json`: values for `rjq --to yaml`, and `write/*.yaml` jaq's output for them under
  each layout in `yaml.sh`.
- `roundtrip.list`: read cases for `rjq --from yaml --to yaml .` over all of them at once, with
  jaq's output in `roundtrip.expected`.

## yaml-test-suite license

MIT License

Copyright (c) 2016-2020 Ingy döt Net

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
