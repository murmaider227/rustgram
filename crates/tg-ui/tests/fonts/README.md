# Fonts of the tests

Parts of the Noto fonts (SIL Open Font License 1.1, `OFL.txt`; no reserved font name), only for tests: the program uses the fonts
of the system for these scripts. Made from the hinted Regular fonts of
[notofonts.github.io](https://github.com/notofonts/notofonts.github.io/tree/main/fonts) with

```bash
pyftsubset NotoSansArabic-Regular.ttf --unicodes="0600-06FF,200C-200F,25CC" --layout-features='*' --no-hinting
pyftsubset NotoSansHebrew-Regular.ttf --unicodes="0590-05FF,200C-200F,25CC" --layout-features='*' --no-hinting
pyftsubset NotoSansDevanagari-Regular.ttf --unicodes="0900-097F,200C-200D,25CC" --layout-features='*' --no-hinting
pyftsubset NotoSansThai-Regular.ttf --unicodes="0E00-0E7F,25CC" --layout-features='*' --no-hinting
```

`DejaVuSans-plain-subset.ttf` is a part of DejaVu Sans (`DejaVu-LICENSE.txt`: free, may be changed under another name than "Bitstream"
or "Vera") without its tables for joining letters, as in GNU Unifont:

```bash
pyftsubset DejaVuSans.ttf --unicodes="0020,0600-064F,0679,067E,0686,0698,06A9,06AF,06CC,200C-200D,FB56-FB59,FB7A-FB7D,FB8A-FB95,FBFC-FBFF,FE80-FEF4" \
  --layout-features='' --drop-tables+=GSUB,GPOS,GDEF --no-hinting --output-file=DejaVuSans-plain-subset.ttf
```
