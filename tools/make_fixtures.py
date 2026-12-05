#!/usr/bin/env python3
"""Build the test PDFs in tests/fixtures.

Each one reproduces a way real documents leak what their authors meant to remove. Every secret
is fictional. Needs: pymupdf reportlab pikepdf pillow fonttools, the qpdf command, and Liberation Sans.

    python tools/make_fixtures.py tests/fixtures
"""
import io
import os
import subprocess
import sys

import pikepdf
import pymupdf
from PIL import Image
from reportlab.lib.pagesizes import letter
from reportlab.pdfgen import canvas

OUT = sys.argv[1] if len(sys.argv) > 1 else "tests/fixtures"
os.makedirs(OUT, exist_ok=True)


def path(name):
    return os.path.join(OUT, name)


def memo(c, lines, y=720):
    c.setFont("Helvetica", 11)
    for line in lines:
        c.drawString(72, y, line)
        y -= 16
    return y


# 1. Black boxes drawn over text that is still there.
c = canvas.Canvas(path("blackbox.pdf"), pagesize=letter)
c.setTitle("Settlement summary")
c.setAuthor("Records Office")
c.setFont("Helvetica-Bold", 14)
c.drawString(72, 750, "SETTLEMENT SUMMARY")
memo(c, [
    "The parties agreed to settle the claim on the terms below.",
    "Claimant: Jordan Vale of 14 Harbor Lane, Port Ellis",
    "Amount paid: $2,450,000 in two instalments",
    "The respondent admits no liability.",
])
c.setFillColorRGB(0, 0, 0)
c.rect(120, 702, 290, 13, fill=1, stroke=0)   # covers the claimant line after "Claimant:"
c.rect(140, 686, 100, 13, fill=1, stroke=0)   # covers the amount
c.showPage()
c.save()

# 2. Redacted properly, but saved incrementally: the original is still in the file.
c = canvas.Canvas(path("_base.pdf"), pagesize=letter)
c.setTitle("Internal review")
c.setAuthor("A. Mercer")
c.setCreator("Draft Writer 3.1")
memo(c, [
    "INTERNAL REVIEW - DRAFT",
    "Source for the leak: the night shift supervisor, K. Osei",
    "Next step: interview the warehouse staff on Friday.",
])
c.showPage()
memo(c, ["Appendix: call logs for March, 41 entries."])
c.showPage()
c.save()
doc = pymupdf.open(path("_base.pdf"))
doc.save(path("incremental.pdf"))
doc.close()
doc = pymupdf.open(path("incremental.pdf"))
page = doc[0]
for r in page.search_for("the night shift supervisor, K. Osei"):
    page.add_redact_annot(r, fill=(0, 0, 0))
page.apply_redactions()
doc.set_metadata({**doc.metadata, "author": "Legal Dept", "modDate": "D:20260304101500+00'00'"})
doc.saveIncr()
doc.close()
doc = pymupdf.open(path("incremental.pdf"))
doc.delete_page(1)
doc.set_metadata({**doc.metadata, "modDate": "D:20260305093000+00'00'"})
doc.saveIncr()
doc.close()
os.remove(path("_base.pdf"))

# 3. Hidden in plain sight: white text, invisible text, tiny text, off-page text, an
#    unapplied redaction mark, a comment, an attachment, and a photo with GPS in its EXIF.
c = canvas.Canvas(path("_hidden.pdf"), pagesize=letter)
c.setTitle("Quarterly newsletter")
memo(c, ["QUARTERLY NEWSLETTER", "Everything is on schedule for the spring launch."])
c.setFillColorRGB(1, 1, 1)
c.drawString(72, 600, "white text: launch slips to August, do not tell the board")
c.setFillColorRGB(0, 0, 0)
c.saveState()  # render mode is part of the graphics state: keep it to this line
t = c.beginText(72, 580)
t.setTextRenderMode(3)
t.setFont("Helvetica", 11)
t.textLine("invisible text: budget overrun 38 percent")
c.drawText(t)
c.restoreState()
c.setFont("Helvetica", 0.5)
c.drawString(72, 560, "tiny text: vendor kickback account 4471")
c.setFont("Helvetica", 11)
c.drawString(72, 1400, "off-page text: draft paragraph removed by editor")
c.drawString(72, 520, "Contact the press office for details.")
c.showPage()
c.save()
doc = pymupdf.open(path("_hidden.pdf"))
page = doc[0]
r = page.search_for("press office")[0]
page.add_redact_annot(r, fill=(0, 0, 0))  # marked, never applied
a = page.add_text_annot((400, 100), "Reviewer note: remove the August date before sending")
a.set_info(title="M. Ruiz")
a.update()
img = Image.new("RGB", (64, 48), (200, 120, 40))
exif = Image.Exif()
exif[0x010F] = "Pixel"
exif[0x0110] = "Pixel 9 Pro"
exif[0x0132] = "2026:02:11 16:42:05"
gps = {1: "N", 2: (51.0, 30.0, 26.5), 3: "W", 4: (0.0, 7.0, 39.9)}
exif[0x8825] = gps
buf = io.BytesIO()
img.save(buf, "JPEG", exif=exif.tobytes())
page.insert_image(pymupdf.Rect(400, 600, 464, 648), stream=buf.getvalue())
doc.embfile_add("salaries.csv", b"name,salary\nA. Mercer,182000\nK. Osei,64000\n", filename="salaries.csv")
doc.set_xml_metadata("""<?xpacket begin="" id="W5M0MpCehiHzreSzNTczkc9d"?>
<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
<rdf:Description rdf:about="" xmlns:xmp="http://ns.adobe.com/xap/1.0/" xmlns:xmpMM="http://ns.adobe.com/xap/1.0/mm/"
 xmlns:stEvt="http://ns.adobe.com/xap/1.0/sType/ResourceEvent#" xmlns:dc="http://purl.org/dc/elements/1.1/">
<xmp:CreateDate>2026-02-10T09:12:00Z</xmp:CreateDate>
<xmp:CreatorTool>Microsoft Word for Microsoft 365</xmp:CreatorTool>
<xmpMM:DocumentID>uuid:1b4e28ba-2fa1-11d2-883f-0016d3cca427</xmpMM:DocumentID>
<xmpMM:History><rdf:Seq>
<rdf:li rdf:parseType="Resource"><stEvt:action>created</stEvt:action><stEvt:when>2026-02-10T09:12:00Z</stEvt:when><stEvt:softwareAgent>Microsoft Word for Microsoft 365</stEvt:softwareAgent></rdf:li>
<rdf:li rdf:parseType="Resource"><stEvt:action>saved</stEvt:action><stEvt:when>2026-02-12T17:03:41Z</stEvt:when><stEvt:softwareAgent>Adobe Acrobat Pro 24.1</stEvt:softwareAgent><stEvt:changed>/</stEvt:changed></rdf:li>
</rdf:Seq></xmpMM:History>
<dc:creator><rdf:Seq><rdf:li>Mira Ruiz</rdf:li></rdf:Seq></dc:creator>
</rdf:Description></rdf:RDF></x:xmpmeta>
<?xpacket end="w"?>""")
doc.save(path("hidden.pdf"))
doc.close()
os.remove(path("_hidden.pdf"))

# 4. Content replaced, old version left behind as an object nothing points to any more
#    (what some editors leave after "delete" when they rewrite the file without cleaning up).
def raw_pdf(objs):
    out = bytearray(b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n")
    offs = []
    for i, body in enumerate(objs, 1):
        offs.append(len(out))
        out += b"%d 0 obj\n" % i + body + b"\nendobj\n"
    x = len(out)
    out += b"xref\n0 %d\n0000000000 65535 f \n" % (len(objs) + 1)
    for o in offs:
        out += b"%010d 00000 n \n" % o
    out += b"trailer\n<< /Size %d /Root 1 0 R >>\nstartxref\n%d\n%%%%EOF\n" % (len(objs) + 1, x)
    return bytes(out)


def stream(data, extra=b""):
    import zlib
    z = zlib.compress(data)
    return b"<< /Length %d /Filter /FlateDecode%s >>\nstream\n" % (len(z), extra) + z + b"\nendstream"


new_text = b"BT /F1 11 Tf 72 720 Td (Press release: results will be published on 1 May.) Tj ET"
old_text = b"BT /F1 11 Tf 72 720 Td (Press release: results will be published on 1 May.) Tj 0 -16 Td (Preliminary figure: 12,400 cases.) Tj ET"
with open(path("orphan.pdf"), "wb") as f:
    f.write(raw_pdf([
        b"<< /Type /Catalog /Pages 2 0 R >>",
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 5 0 R /Resources << /Font << /F1 4 0 R >> >> >>",
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>",
        stream(new_text),
        stream(old_text),
    ]))

# 5. Same incremental file through qpdf: object streams + xref streams, and linearized.
subprocess.run(["qpdf", "--object-streams=generate", path("blackbox.pdf"), path("objstm.pdf")], check=True)
subprocess.run(["qpdf", "--linearize", path("blackbox.pdf"), path("linearized.pdf")], check=True)

# 6. A redaction applied properly (the text is gone), in a subset TrueType font, as word
# processors embed them. The gap and the font's leftover letters still give the name away.
# Needs fonttools for PyMuPDF's subsetting.
d = pymupdf.open()
pg = d.new_page(width=612, height=792)
pg.insert_font(fontname="body", fontfile="/usr/share/fonts/liberation/LiberationSans-Regular.ttf")
y = 72
for line in ["Memorandum: personnel review",
             "The source for the article was Kwame Osei, who worked nights.",
             "He was interviewed by the deputy director on 12 March.",
             "The deputy director asked that the file be closed."]:
    pg.insert_text((72, y), line, fontname="body", fontsize=11)
    y += 16
d.set_metadata({"title": "Personnel review", "producer": "fixture"})
d.subset_fonts()
d = pymupdf.open("pdf", d.tobytes(garbage=4, deflate=True))
for r in d[0].search_for("Kwame Osei"):
    d[0].add_redact_annot(r, fill=(0, 0, 0))
d[0].apply_redactions()
# PyMuPDF closes the hole short by the first removed letter's width. Acrobat, the usual tool,
# keeps everything after the redaction exactly where it was: do the same.
import re
xref = d[0].get_contents()[0]
gap = pymupdf.Font(fontfile="/usr/share/fonts/liberation/LiberationSans-Regular.ttf").text_length("Kwame Osei", 1) * 1000
d.update_stream(xref, re.sub(rb">-[0-9.]+<", b">-%.3f<" % gap, d.xref_stream(xref), count=1))
d.save(path("sealed.pdf"), garbage=4, deflate=True)

# 7. A page lifted out of sealed.pdf into a new document: new file ID, new metadata, but the
# font subset keeps its random tag, which ties the two together.
src = pymupdf.open(path("sealed.pdf"))
ex = pymupdf.open()
ex.insert_pdf(src)
ex.set_metadata({"title": "Forwarded excerpt", "producer": "another tool"})
ex.save(path("excerpt.pdf"), garbage=4, deflate=True)

# 8. A colour scan of a page from a colour laser printer that hides a Xerox DocuColor tracking
# code: a faint 15 x 8 grid of yellow dots, repeated across the page. Scanned at 600 dpi, slightly
# askew, JPEG-compressed with the usual halved colour resolution. The serial and time are made up.
from PIL import ImageDraw, ImageFilter, ImageFont
import math
import random


def docucolor(serial, y, mo, d, hh, mm):
    m = [[0] * 15 for _ in range(8)]

    def put(col, v):
        for r in range(1, 8):
            m[r][col - 1] = (v >> (7 - r)) & 1

    for col, v in [(2, mm), (5, hh), (6, d), (7, mo), (8, y % 100), (10, 127),
                   (11, serial[3]), (12, serial[2]), (13, serial[1]), (14, serial[0])]:
        put(col, v)
    for r in range(1, 8):
        m[r][0] = 1 - sum(m[r][1:]) % 2
    for c in range(15):
        m[0][c] = 1 - sum(m[r][c] for r in range(1, 8)) % 2
    return m


DPI, S = 600, 2
W, H = int(4.5 * DPI), int(3 * DPI)
big = Image.new("RGB", (W * S, H * S), (246, 245, 241))
dr = ImageDraw.Draw(big)
code = docucolor([0, 48, 21, 93], 2024, 8, 2, 23, 47)
pitch = 1.016 / 25.4 * DPI * S
turn = math.radians(0.4)
for tj in range(int(H * S / pitch / 12) + 2):
    for ti in range(int(W * S / pitch / 20) + 2):
        for r in range(8):
            for c in range(15):
                if code[r][c]:
                    gx, gy = (ti * 20 + c) * pitch + 50, (tj * 12 + r) * pitch + 35
                    x, y = gx * math.cos(turn) - gy * math.sin(turn), gx * math.sin(turn) + gy * math.cos(turn)
                    rad = 0.055 / 25.4 * DPI * S
                    dr.ellipse([x - rad, y - rad, x + rad, y + rad], fill=(250, 238, 40))
font = ImageFont.truetype("/usr/share/fonts/liberation/LiberationSerif-Regular.ttf", 34 * S)
lines = ["FIELD OFFICE - INTERNAL", "", "Shipment 4471 was moved to the north depot", "on Friday night. Only three people knew the",
         "route in advance. Keep this note off email.", "", "                          - R."]
dr.rectangle([180 * S, (190 + 2 * 62) * S - 4, 1640 * S, (190 + 2 * 62 + 46) * S], fill=(250, 240, 120))
for i, line in enumerate(lines):
    dr.text((180 * S, (190 + i * 62) * S), line, fill=(28, 28, 32), font=font)
scan = big.resize((W, H), Image.LANCZOS).filter(ImageFilter.GaussianBlur(0.6))
rng = random.Random(7)
px = scan.load()
for _ in range(W * H // 6):
    x, y = rng.randrange(W), rng.randrange(H)
    p = px[x, y]
    n = rng.randint(-4, 4)
    px[x, y] = tuple(max(0, min(255, v + n)) for v in p)
buf = io.BytesIO()
scan.save(buf, "JPEG", quality=85, subsampling=2)
d = pymupdf.open()
pg = d.new_page(width=612, height=792)
pg.insert_image(pymupdf.Rect(72, 72, 72 + 4.5 * 72, 72 + 3 * 72), stream=buf.getvalue())
d.set_metadata({"title": "scan", "producer": "fixture scanner"})
d.save(path("printed.pdf"), garbage=4, deflate=True)

print("fixtures in", OUT)
for f in sorted(os.listdir(OUT)):
    print(f"  {f:20} {os.path.getsize(path(f)):7} bytes")
