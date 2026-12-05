# palimpsest

**PDF archaeology: get back what a PDF's authors thought they had removed.**

A palimpsest is a manuscript that was scraped clean and written over, where the original text can still be read underneath. PDFs are often the same. Editors append changes instead of rewriting the file, so earlier versions stay inside it. A black box drawn over text leaves the text in place, just covered. "Deleted" pages, replaced paragraphs and old metadata sit in the file with nothing pointing to them.

palimpsest reads a PDF at the level of its bytes and digs all of that out:

- **Earlier versions.** Each incremental save adds a layer. palimpsest rebuilds every earlier version as a complete PDF and diffs them word by word, so you can see exactly what was taken out and when.
- **Failed redactions.** It recovers text under black boxes, under black images and under box annotations. It also finds text blacked out with a highlighter (black on black) and redaction marks that were added but never applied.
- **Redactions that were applied properly, measured.** The text is gone, but the hole isn't. palimpsest measures each one against the font, to a hundredth of a point, and checks which names fit. It also finds **ghost letters**: letters an embedded font still carries even though no text in the document draws them. Those are usually the letters of whatever was removed.
- **Constellations of documents.** Give it a folder and it shows which files are related, as a live star map. It links them through fingerprints their authors never see:
  - XMP document IDs that survive "Save As";
  - the file ID every incremental save keeps;
  - identical embedded pictures;
  - font subsets cut in the same writing session;
  - the same people and the same passages.
- **The printer's signature.** Colour laser printers hide a faint grid of yellow dots on every page they print. When such a page is scanned in colour, the dots come along into the PDF. palimpsest finds them, fits the grid and decodes the Xerox DocuColor layout: **the printer's serial number and the date and time it printed the page.**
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

### The Oracle: measuring redactions that worked

![A properly applied redaction measured against its font: the typed suspect fits to 0.04 pt and uses both ghost letters](docs/screenshots/oracle.png)

A redaction tool that does its job deletes the text. Two things usually survive it:

- **The hole's width.** The words either side keep their positions, so the gap between them is exactly as wide as the removed text in that font. Every letter has its own width, so only some names fit.
- **The letters.** Fonts are usually embedded as subsets: only the letters the document used when it was written. Redaction tools rarely cut the font down again, so letters that only the removed text used are still inside it. These are the **ghost letters**.

In x-ray, a measured redaction shows its width on calipers above the hole. A reel of names spins inside it and lands on what fits. The Oracle tab shows each font's letters with the ghosts glowing. Type the names you suspect and every hole re-ranks them as you type. When a font holds only one redaction, the hole must contain all of that font's ghost letters, which narrows thousands of names to a handful.

palimpsest only names candidates when the measurement can tell them apart:
- **Gaps measured between words** are exact, and are searched against the document's own names and about 68,000 common names.
- **Boxes with no word on both sides** are only roughly the text's size. They are checked only against your own list and text recovered from earlier versions.
- **When too many names fit**, it says how many and names none, so it never puts a random person's name next to a real redaction.

![Text recovered from an earlier version fits the hole left in the final one to 0.00 pt](docs/screenshots/oracle-recovered.png)

### Constellations: how a pile of documents is related

![28 PDFs as a star map: rewrites of one file, encrypted copies, a page lifted into a new file, the Mueller report quoted by two court filings](docs/screenshots/constellation.png)

Drop several PDFs or a folder on the window, or click **a folder of PDFs** on the home screen. Each file becomes a star:
- its size grows with the page count;
- its colour shows what palimpsest found inside;
- it gets spikes when there is something to see.

Stars appear as files are read, and related ones pull together into constellations. Each kind of tie is its own coloured strand, with light running along it:

| Strand | What it means |
|---|---|
| same source document | an XMP document ID both share, or one derived from the other |
| same original file | the permanent first trailer ID: copies, re-saves, encrypted or linearized versions |
| same picture | an embedded image identical byte for byte |
| fonts from one session | a font subset tag (the random `ABCDEF+` in `ABCDEF+Arial`) both carry. Tags are drawn at random each time a file is written, so a shared one means the files were written together, or one was built from the other. Placeholder tags such as `AAAAAA+` are ignored. |
| same printer | the same printer serial, read from tracking dots in the scans |
| same passages | at least three runs of eight words in common |
| same person | the same author or commenter (shown, but not used to group) |

Click a star for everything that ties it to the others, with the evidence. Double-click to open it, and **‹ Constellation** takes you back. On the command line: `palimpsest link FOLDER` (`--json`, `--all`).

### The Printer: tracking dots in colour scans

![A scan under the blue lamp: the yellow dot grid, the DocuColor block outlined, its columns read out as serial 00482193, printed 2024-08-02 23:47](docs/screenshots/printer.png)

Many colour laser printers and copiers add a **Machine Identification Code** to every page: dots about a tenth of a millimetre across, in yellow on white, which the eye can't pick out. A colour scan at 300–600 dpi often keeps them. When a scanned page carries them, a **Printer** tab appears:
- a blue lamp sweeps across the scan, and under it the yellow dots turn into bright points on dark paper (the same trick as looking at a print under blue light);
- the grid they sit on is drawn in, and each dot gets a ring;
- the DocuColor block is outlined on the scan, then read column by column, with the serial number and print time typed out.

Hover a column of the block to see what it holds and where its dots are on the scan.

The decoding follows the [EFF's 2005 DocuColor guide](https://w2.eff.org/Privacy/printers/docucolor/). The block is 15 columns by 8 rows. The top row and the leftmost column are odd parity, and palimpsest uses them to put a single damaged dot right. The columns hold the minute, hour, day, month, year and a serial number, two digits per column. The pattern repeats all over the page. palimpsest votes across every copy and says how many copies agree on their own. It reads the block whichever way up the page was scanned.

Other makers use other layouts, whose meanings have not been published. For those, palimpsest shows the repeating pattern it found, and doesn't guess what it means.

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
palimpsest file.pdf --guess names.txt    # test suspects against each redaction (a file, one per line)
palimpsest file.pdf -g "Ann Lee,Bo Park" # ...or names separated by commas

palimpsest link folder/                  # which documents are related, and why
palimpsest gui folder/                   # ...as a star map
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
5. **Measuring what was removed properly.** A redaction is a dark box with no text under it, sitting on a line of text. When there are words on both sides in the same font, the hole's width is the gap between them. Otherwise it is the box's width, which is only approximate. Candidate widths come from the font's own width table, plus the character and word spacing in force. On justified lines, the spaces are widened by the median stretch measured from that line's visible word gaps. Ghost letters come from the embedded font program itself. For TrueType, that is the glyphs that have outlines, mapped through the font's cmap as a PDF reader would. For Type 1, it is the declared `/CharSet`. Any character that some text in the document draws is subtracted. Fonts that carry all of printable ASCII were never cut down, and are skipped.
6. **Tracking dots.** Every colour image at least 900 pixels on its short side is decoded at full resolution: JPEG, or raw RGB/CMYK. The image's resolution comes from the size the page shows it at. "Yellow" means pale pixels whose blue falls below their red and green by more than blank paper's own spread. Specks larger than half a millimetre are ink, not dots, and are dropped. Pieces of one dot split by JPEG are merged, and faint specks are discarded. The grid's angle and spacing come from the distances between neighbouring dots. It is then refined by least squares, working outward from the middle so a tilted scan stays on the grid. Shifting the dot pattern along each axis and counting the dots that land on dots gives the repeat period. All copies are folded into one and voted cell by cell. Every 15×8 window of the result, in all 8 orientations, is tried as a DocuColor block. A window counts only if its parity holds (or one dot can be put right), its fields are in range, and it has the all-dots separator column or a clear border.
7. **Traces.** It reads the document info and XMP (including `xmpMM:History`, document IDs and derived-from). It also collects annotations and form fields, attachment and script name trees, signature byte ranges, page thumbnails and `PieceInfo`. It parses the EXIF blocks of JPEG photos for camera, time and GPS. Every dated event goes on one timeline.

## What has been tested

- **Fixtures that reproduce real failures** (`tools/make_fixtures.py` builds them):
  - a box drawn over text;
  - a properly applied redaction followed by an incremental save;
  - a deleted page;
  - white, invisible, tiny and off-page text;
  - a redaction mark that was never applied;
  - comments, attachments, XMP history, and a photo with GPS in its EXIF;
  - content replaced with the old object left behind;
  - a redaction applied properly with PyMuPDF over a word-processor-style font subset, where the following text is kept in place as Acrobat does (PyMuPDF itself shifts it by one letter's width);
  - a 600 dpi colour scan, JPEG-compressed with halved colour resolution and tilted 0.4°, of a page carrying a DocuColor dot code. It has a yellow highlighter stroke, and text drawn over some of the dots;
  - the same files as object streams, linearized, and encrypted (RC4 40/128-bit and AES-128/256, through qpdf), plus a password-locked file.

  There are 49 unit tests. Tracking dots are also tested on drawn pages with lost dots, an upside-down scan, and paper with a highlighter stroke and random yellow specks, which must give nothing.
- **A real LibreOffice document.** A Writer file with names blacked out using a black character background, plus a black rectangle shape over a sentence, exported to PDF. palimpsest recovered all three passages, to the letter.
- **Real public PDFs:**
  - IRS forms (Designer, with XFA and incremental saves);
  - an arXiv paper (pdfTeX);
  - a US Courts form (Acrobat Distiller);
  - DOJ court filings (iText, scanned with OCR);
  - the 448-page 2020 release of the Mueller report (Acrobat), read in about 3 seconds;
  - 60 documentation PDFs on a Linux system.

  None crashed. Text extraction recovers 92–100% of the words `pdftotext` finds.

  Measured redactions and ghost letters stay quiet on documents that were never redacted. On the Mueller report, palimpsest measures its properly applied redactions. It also finds that the italic font on the redacted appendix pages still carries 6, B, I, K, L, M, R, T, Y, k and w, which nothing on those pages draws; fontTools confirmed this independently. In a 2018 public court exhibit, the font behind a redacted e-mail address and mobile number still carries @, + and all ten digits. palimpsest names no candidates for either: too many fit.

  The checks stay quiet on ordinary files. In the Mueller report they found only old redaction labels ("Investigative Technique", "Grand Jury") under newer "Harm to Ongoing Matter" boxes, and say exactly that: the redacted content itself was removed properly. Each false alarm found during this testing was fixed and is covered by a test or rule: frame borders, form fields, figure clipping, and labels.

The tracking-dot search found no grid in any of these files. Only three of them have colour images large enough to be checked, all scanned at 200 dpi or less, and the extra search added no measurable time. **The dot decoder has not yet been run on a real printed-and-scanned page.** It has been tested on the generated scan above, which models a real one: JPEG at quality 85 with halved colour resolution, blur, noise, a tilt, and text and a highlighter stroke over the dots. Reports from real scans are welcome.

palimpsest has **not** been run on a document known to leak in the wild. The best-known case, the January 2019 Manafort filing, was not downloadable from here. Running it on such documents is the obvious next test, and reports are welcome.

## Limits

- **A width is evidence, not an answer.** Many names can share a width. palimpsest says how many fit, and puts names next to a redaction only when few do, or when they come from your list or from recovered text. Ghost letters can also come from text removed elsewhere in the document, or from pages that were cut out of a longer original.

- **It finds what is in the file, not what was in someone's head.** Properly redacted, flattened or re-saved PDFs ("Save As", "Print to PDF", "Sanitize") contain nothing to recover, and palimpsest will say so.
- **Tracking dots need a colour scan at 300 dpi or better**, and survive JPEG only at decent quality. Black-and-white or greyscale scans, and anything re-compressed hard, lose them. Only the DocuColor layout is decoded. Newer printers use other codes, and some makers have stopped printing them. The time is the printer's own clock, which may be wrong and has no time zone. The serial may be six digits or eight. Printers that print no dots, and pages printed on an inkjet, leave nothing to find.
- **Scanned pages are pictures.** A black bar burned into a scanned image can't be undone. palimpsest doesn't do OCR.
- **Text needs a decodable font.** Fonts with no Unicode mapping and custom encodings can come out as symbols. Leftover content whose fonts are gone is read with a Latin fallback, and unreadable lines are dropped.
- **Covered means overlapped by something drawn later**, judged from geometry and colour. Exotic cases slip through, such as blend modes, soft masks, patterns, and text drawn as vector outlines.
- **Dates are what the software wrote.** Clocks can be wrong and metadata can be edited.
- **Encryption:** only the standard security handler, with an empty password or the one you give it. Certificate (public-key) encryption isn't supported.

Use it on documents you are entitled to examine. Recovered text can be personal or privileged.

## Credits

- Real test documents: US Internal Revenue Service forms, the US Department of Justice's 2020 release of the Special Counsel's report, US Courts form AO 240, and *Attention Is All You Need* (Vaswani et al., arXiv:1706.03762). All were used for testing only and none are distributed here.
- Test fixtures were generated with [ReportLab](https://www.reportlab.com/), [PyMuPDF](https://pymupdf.readthedocs.io/), [pikepdf](https://pikepdf.readthedocs.io/), [qpdf](https://qpdf.sourceforge.io/) and [LibreOffice](https://www.libreoffice.org/).
- The tracking-dot decoding follows the EFF's *DocuColor Tracking Dot Decoding Guide* (Seth Schoen, Robert Lee, Patrick Murphy, Joel Alwen and Andrew "bunnie" Huang, 2005). For many more printer layouts, and for anonymising your own prints, see DEDA by Richter, Escher, Schönfeld and Strufe (*Forensic Analysis and Anonymisation of Printed Documents*, IH&MMSec 2018). palimpsest shares no code with it.
- The width attack follows Bland, Iyer and Levchenko, *Story Beyond the Eye: Glyph Positions Break PDF Text Redaction* (PETS 2023), in its simplest form. The common-name lists are compiled from public census name frequencies.
- Rust crates: [egui/eframe](https://github.com/emilk/egui) (the app), image, rfd, flate2, weezl, aes, md-5, sha2, chrono, clap, serde, ureq, self-replace.

MIT licensed.
