# Bundled fonts

The bundled font files, each a woff2 converted, unchanged, from the TTF of an
official release. `areas/access/datei/core/tests/bundled_fonts_digests.rs`
recomputes each file's SHA-256 against this table.

| File | SHA-256 | Source | Source SHA-256 | Version | Licence |
|---|---|---|---|---|---|
| `jost-regular.woff2` | `550cbe82ccf5be37575a7e7b1290b1c0ab9cf3161fb2b9fb3d869c0cb2155f92` | https://raw.githubusercontent.com/indestructible-type/Jost/3.5/fonts/ttf/Jost-400-Book.ttf | `60de951651870fd2dbbd099a96f9321f183171cd7d73047905787f37d2ec2a13` | Jost 3.5 | OFL 1.1 (`OFL-Jost.txt`) |
| `jost-italic.woff2` | `f6c7e4f09e9786ef8514e9e15f1e0589e91e3e1686ddc0c4f8cadbfeb37c087c` | https://raw.githubusercontent.com/indestructible-type/Jost/3.5/fonts/ttf/Jost-400-BookItalic.ttf | `ded4a63a31d1fac4a69a1fa87bafd614902703cbb16972b4ec4abd0d36e634a3` | Jost 3.5 | OFL 1.1 (`OFL-Jost.txt`) |
| `jost-medium.woff2` | `819e09da5e7fae07d7dadcd03923eed9ed9d8f83f0fd280c466ce25c3fad28c3` | https://raw.githubusercontent.com/indestructible-type/Jost/3.5/fonts/ttf/Jost-500-Medium.ttf | `70a969b31bb2089340e442d4520f1b418eb389b881418451d22824a389648a31` | Jost 3.5 | OFL 1.1 (`OFL-Jost.txt`) |
| `jost-medium-italic.woff2` | `2ce3fbd4339ec5d8344c46f23c1105668094cd02a874eda8978461711edffa8c` | https://raw.githubusercontent.com/indestructible-type/Jost/3.5/fonts/ttf/Jost-500-MediumItalic.ttf | `1f8fec04d7e58a7391b55546ec1a5d60db08c6ddcd1420308659ec383f065b2c` | Jost 3.5 | OFL 1.1 (`OFL-Jost.txt`) |
| `junicode-regular.woff2` | `1aa78787e1698850996c6294fb78952881954f3e61bb6dfea2be07e02683e111` | https://raw.githubusercontent.com/psb1558/Junicode-font/v1.003/legacy/Junicode.ttf | `d86d4ef6c9da50d4a4e50aa78293684f8cd44299bfbbd9c69fd8fccbacb6b62f` | Junicode 1.003 | OFL 1.1 (`OFL-Junicode.txt`) |
| `junicode-bold.woff2` | `e9c35e833be0468f5fe1849d2abac40d502081d5eaf7269f331636df8d4c4928` | https://raw.githubusercontent.com/psb1558/Junicode-font/v1.003/legacy/Junicode-Bold.ttf | `a6bb231c72761d5a84a5adccba2d1dce240c318519f8bc0691eed9a9c01eeef2` | Junicode 1.003 | OFL 1.1 (`OFL-Junicode.txt`) |
| `junicode-italic.woff2` | `698ba0248b4085a05f7eb1c4a9d00160f34f86b654f2e10fe43d036c3e962c75` | https://raw.githubusercontent.com/psb1558/Junicode-font/v1.003/legacy/Junicode-Italic.ttf | `9bb599686b15aad21a5d9c071781e5fc345127fb3f6301fe02f7a91808eb639d` | Junicode 1.003 | OFL 1.1 (`OFL-Junicode.txt`) |
| `junicode-bold-italic.woff2` | `296a8406cec2ce420e8f9b83719f7fbc474458920d361b2e97ebb80c6cef0388` | https://raw.githubusercontent.com/psb1558/Junicode-font/v1.003/legacy/Junicode-BoldItalic.ttf | `b8af4fefc7b54f4df29f327c178a6b6d4d8ce91a1d416740c02f457c9323e83c` | Junicode 1.003 | OFL 1.1 (`OFL-Junicode.txt`) |
| `roboto-mono-regular.woff2` | `cd4ef1b3220e22c52773e577a0a5e75b4c461e166bf2fc8ce6f7bbe257639c2b` | https://raw.githubusercontent.com/googlefonts/RobotoMono/v3.001/fonts/ttf/RobotoMono-Regular.ttf | `af0bff7599c3df3831755c16e39b3c496df74b8c8d8a1161b14dc8461be17cb4` | Roboto Mono 3.001 | OFL 1.1 (`OFL-RobotoMono.txt`) |

`OFL-Junicode.txt` and `OFL-RobotoMono.txt` are the releases' own `OFL.txt` (Junicode
`v1.003`, Roboto Mono `v3.001`), each with its copyright line.
`OFL-Jost.txt` is Jost's `OFL.txt` as Google Fonts publishes it
(`ofl/jost/OFL.txt` in `google/fonts`), with the Jost Project Authors'
copyright line: the `3.5` release itself ships the licence without one.

## Conversion

fontTools 4.60.2 with brotli 1.2.0 (Python 3.9), one call per file; the output is the
same bytes on every run:

```bash
python3 -c "import sys; from fontTools.ttLib import woff2; woff2.compress(sys.argv[1], sys.argv[2])" Junicode.ttf junicode-regular.woff2
```
