# palimpsest

**PDF archaeology: get back what a PDF's authors thought they had removed.**

A palimpsest is a manuscript that was scraped clean and written over, where the original text can still be read underneath. PDFs are often the same. Editors append changes instead of rewriting the file, so earlier versions stay inside it. A black box drawn over text leaves the text in place, just covered. "Deleted" pages, replaced paragraphs and old metadata sit in the file with nothing pointing to them.

palimpsest reads a PDF at the level of its bytes and digs all of that out:

- **Earlier versions.** Each incremental save adds a layer. palimpsest rebuilds every earlier version as a complete PDF and diffs them word by word, so you can see exactly what was taken out and when.
- **Failed redactions.** It recovers text under black boxes, under black images and under box annotations. It also finds text blacked out with a highlighter (black on black) and redaction marks that were added but never applied.
- **Text hidden in plain sight:** white on white, invisible render mode, under 1 pt, off the page, clipped away, fully transparent, or in a switched-off layer.
- **Leftovers.** Objects nothing in the document uses any more: replaced page content, removed pages and images, old annotations and old metadata. It reads the text out of them.
- **Traces:**
  - authors and the software chain;
  - edit history from XMP, and places where XMP and the document info disagree;
  - comments with their authors;
  - form values, attachments, scripts and links;
  - stored thumbnails and editors' private data;
  - signatures, and changes made after signing;
  - camera, time and **GPS from photos' EXIF**;
  - a merged timeline of all of it.

It comes as a desktop app with an animated x-ray view of each page, and as a command-line tool. It needs nothing else installed. It decrypts files that are "protected" but open without a password (RC4 and AES-128/256), and takes `--password` for files that need one.

## The app

Run `palimpsest` with no arguments, or `palimpsest gui file.pdf`, and drop a PDF on the window.

![The x-ray view peels black boxes and a highlighter off a LibreOffice document](docs/screenshots/xray.png)

- **Each page, rebuilt from its own drawing commands.** Text, boxes, images and scans are drawn in the order the file paints them, so what you see is the page a reader sees.
- **X-ray** (`X`, or the switch). The page turns into dark film and dark ink turns light. Covering boxes fade to dashed outlines, and the text under them glows amber. White, invisible, off-page and microscopic text lights up cyan. Text too small to read gets a magnified label. Covered text that sits under a visible label (an old redaction label under a new one) floats up into its own tag.
- **Click any finding** and the camera flies to it, switching to the right version and page, with a pulse on the spot.
- **The version scrubber** steps through every save inside the file. Words that a later save removed are struck through in red, and added words are underlined in green. A banner marks pages that a later version deletes. Right-click a version to save it as its own PDF.
- **Side panel tabs:**
  - Findings;
  - Versions, on a timeline;
  - Leftovers, with their recovered text;
  - Traces: people, software, comments, form values, attachments, and photo GPS with a map link;
  - a Timeline of every dated event.
- **Export everything** writes the same folder as `--extract`.
- **Controls:** drag to pan, scroll to zoom, double-click or `F` to fit. `←`/`→` change page and `[`/`]` change version. Click the page number to type one.

| Text placed off the page, white, invisible and microscopic | A deletion between versions | Old labels under new boxes (Mueller report) |
|---|---|---|
| ![hidden](docs/screenshots/hidden.png) | ![versions](docs/screenshots/versions.png) | ![labels](docs/screenshots/labels.png) |

Nothing leaves your computer: there are no network calls except `palimpsest update`.

## The command line

```
$ palimpsest incremental.pdf
 [1/5] file        incremental.pdf  ·  3.7 KB  ·  PDF 1.3
 [2/5] structure   17 objects  ·  3 versions inside: the original plus 2 incremental saves
 [3/5] pages       1 page in the current version
 [4/5] text        2 passages recovered  ·  0 hidden in plain sight  ·  6 leftover objects
 [5/5] traces      4 on the timeline  ·  0 comments  ·  0 attachments  ·  0 photos with EXIF

  ┌─ 2 PASSAGES RECOVERED  ·  TEXT SOMEONE TRIED TO REMOVE ─────────────────────────────────┐
  │ p1 removed in revision 2: the night shift supervisor, K. Osei                           │
  │ p2 removed in revision 3 (pages deleted: 2): Appendix: call logs for March, 41 entries. │
  └─────────────────────────────────────────────────────────────────────────────────────────┘

  RECOVERED
    1  page 1  ·  removed in revision 2
       Source for the leak: ⟦the night shift supervisor, K. Osei⟧
       revision 1 still holds it; saved 2026-03-04 10:15 +00:00
    2  page 2  ·  removed in revision 3 (pages deleted: 2)
       ⟦Appendix: call logs for March, 41 entries.⟧
       revision 2 still holds it; saved 2026-03-05 09:30 +00:00

  VERSIONS  (3)
   #   saved                         size  pages  what changed
   1   2026-12-03 03:24 -05:00     1.7 KB  2      the original, from Draft Writer 3.1 → ReportLab PDF Library
   2   2026-03-04 10:15 +00:00    +1.4 KB  2      1 passage removed  ·  Author: A. Mercer → Legal Dept
   3   2026-03-05 09:30 +00:00     +534 B  1      1 passage removed  ·  deleted page 2
   each earlier version is a complete PDF inside this one: palimpsest revisions incremental.pdf DIR
  ...
```

That file was redacted properly: the redaction tool removed the text from the page. It was then saved incrementally, and that save kept the original underneath. This is how most real-world leaks from "redacted" PDFs happen. (The file is one of the test fixtures, and every name in it is made up.)

## Install

Download the binary for your platform from the [latest release](https://github.com/GPTmadeit/palimpsest/releases/latest), make it executable, and put it on your PATH. Nothing else is needed.

`palimpsest update` replaces itself with the newest release after checking it against the release's SHA-256 list. `palimpsest update --check` only reports.

## Use

```sh
palimpsest                               # open the app
palimpsest gui file.pdf                  # open a file in the app
palimpsest file.pdf                      # the full report in the terminal (same as: palimpsest dig file.pdf)
palimpsest file.pdf --extract out/       # also save every version, recovered text, leftovers, attachments
palimpsest file.pdf --json               # machine-readable report
palimpsest file.pdf --all                # every detail, not just the highlights

palimpsest revisions file.pdf out/       # each earlier version as its own PDF: rev-1.pdf, rev-2.pdf, ...
palimpsest diff file.pdf                 # what changed from the first version to the last, word by word
palimpsest diff file.pdf --from 2 --to 3
palimpsest text file.pdf --rev 1         # all text of version 1, with hidden text marked
palimpsest show file.pdf 12 --rev 1      # object 12 as it was in version 1, stream decoded
palimpsest --password secret locked.pdf  # files that need a password to open
```

`--extract` writes:
- `versions/rev-N.pdf`;
- `text/rev-N.txt`;
- `recovered.txt`;
- `leftovers/` (text, JPEG and PNG);
- `attachments/`;
- `appended.bin` (bytes after the end of the PDF);
- `report.json`.

## How it works

1. **The file's layers.** Every `%%EOF` is a possible cut point. A cut counts as a version only if everything its cross-reference points to lies before it, so a fast-web-view (linearized) file's first-page section isn't mistaken for one. Each version is then the file's own bytes up to that point. palimpsest also walks the file object by object, skipping stream data, to find every object physically present, including ones no cross-reference lists. If the cross-reference is damaged, it rebuilds it from that scan.
2. **Pages, replayed.** For each page of each version, it interprets the drawing commands in order. It tracks the coordinate transforms, fill colour, transparency, clipping, text state, fonts (ToUnicode maps, encodings, glyph widths), optional-content layers, sub-drawings and annotation appearances. The result is where each glyph is, in what colour, and what was painted after it.
3. **Hidden or covered.** A glyph is covered when a dark box, dark image or annotation painted *after* it overlaps it. It is highlighted out when the text matches the colour of whatever is directly under it. It is hidden when invisible, white on white, tiny, off the page, clipped, transparent or in an off layer.

   Several cases are deliberately not counted:
   - scanned pages with an invisible search layer;
   - form fields drawn over a template;
   - table borders drawn as a frame with a hole;
   - a character spilling past a table cell.

   Redaction labels such as "Harm to Ongoing Matter" or "(b)(6)" that sit under newer boxes are reported as labels, not as content.
4. **What was removed.** Consecutive versions are compared line by line, then word by word, by longest common subsequence. Text that disappears and never comes back is "removed". Objects that no version's document refers to any more are read for text, images and metadata.
5. **Traces.** It reads the document info and XMP (including `xmpMM:History`, document IDs and derived-from). It also collects annotations and form fields, attachment and script name trees, signature byte ranges, page thumbnails and `PieceInfo`. It parses the EXIF blocks of JPEG photos for camera, time and GPS. Every dated event goes on one timeline.

## What has been tested

- **Fixtures that reproduce real failures** (`tools/make_fixtures.py` builds them):
  - a box drawn over text;
  - a properly applied redaction followed by an incremental save;
  - a deleted page;
  - white, invisible, tiny and off-page text;
  - a redaction mark that was never applied;
  - comments, attachments, XMP history, and a photo with GPS in its EXIF;
  - content replaced with the old object left behind;
  - the same files as object streams, linearized, and encrypted (RC4 40/128-bit and AES-128/256, through qpdf), plus a password-locked file.

  There are 35 unit tests.
- **A real LibreOffice document.** A Writer file with names blacked out using a black character background, plus a black rectangle shape over a sentence, exported to PDF. palimpsest recovered all three passages, to the letter.
- **Real public PDFs:**
  - IRS forms (Designer, with XFA and incremental saves);
  - an arXiv paper (pdfTeX);
  - a US Courts form (Acrobat Distiller);
  - DOJ court filings (iText, scanned with OCR);
  - the 448-page 2020 release of the Mueller report (Acrobat), read in about 3 seconds;
  - 60 documentation PDFs on a Linux system.

  None crashed. Text extraction recovers 92–100% of the words `pdftotext` finds.

  The checks stay quiet on ordinary files. In the Mueller report they found only old redaction labels ("Investigative Technique", "Grand Jury") under newer "Harm to Ongoing Matter" boxes, and say exactly that: the redacted content itself was removed properly. Each false alarm found during this testing was fixed and is covered by a test or rule: frame borders, form fields, figure clipping, and labels.

palimpsest has **not** been run on a document known to leak in the wild. The best-known case, the January 2019 Manafort filing, was not downloadable from here. Running it on such documents is the obvious next test, and reports are welcome.

## Limits

- **It finds what is in the file, not what was in someone's head.** Properly redacted, flattened or re-saved PDFs ("Save As", "Print to PDF", "Sanitize") contain nothing to recover, and palimpsest will say so.
- **Scanned pages are pictures.** A black bar burned into a scanned image can't be undone. palimpsest doesn't do OCR.
- **Text needs a decodable font.** Fonts with no Unicode mapping and custom encodings can come out as symbols. Leftover content whose fonts are gone is read with a Latin fallback, and unreadable lines are dropped.
- **Covered means overlapped by something drawn later**, judged from geometry and colour. Exotic cases slip through, such as blend modes, soft masks, patterns, and text drawn as vector outlines.
- **Dates are what the software wrote.** Clocks can be wrong and metadata can be edited.
- **Encryption:** only the standard security handler, with an empty password or the one you give it. Certificate (public-key) encryption isn't supported.

Use it on documents you are entitled to examine. Recovered text can be personal or privileged.

## Credits

- Real test documents: US Internal Revenue Service forms, the US Department of Justice's 2020 release of the Special Counsel's report, US Courts form AO 240, and *Attention Is All You Need* (Vaswani et al., arXiv:1706.03762). All were used for testing only and none are distributed here.
- Test fixtures were generated with [ReportLab](https://www.reportlab.com/), [PyMuPDF](https://pymupdf.readthedocs.io/), [pikepdf](https://pikepdf.readthedocs.io/), [qpdf](https://qpdf.sourceforge.io/) and [LibreOffice](https://www.libreoffice.org/).
- Rust crates: [egui/eframe](https://github.com/emilk/egui) (the app), image, rfd, flate2, weezl, aes, md-5, sha2, chrono, clap, serde, ureq, self-replace.

MIT licensed.
