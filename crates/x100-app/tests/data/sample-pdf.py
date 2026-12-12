import sys

image = bytes(
    [255, 140, 0] * 8 + [30, 90, 220] * 8
) * 8
page1 = (
    b"BT /F1 28 Tf 72 720 Td (Fernleaf sample) Tj ET\n"
    b"BT /F1 14 Tf 72 690 Td (Text, a drawing and an image.) Tj ET\n"
    b"0.85 0.1 0.1 rg 72 500 200 120 re f\n"
    b"0 0.5 0.2 RG 6 w 320 500 m 520 620 l S\n"
    b"q 160 0 0 160 320 280 cm /Im1 Do Q\n"
)
page2 = b"BT /F1 20 Tf 72 720 Td (Page two) Tj ET\n"
objects = [
    b"<< /Type /Catalog /Pages 2 0 R >>",
    b"<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>",
    b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 5 0 R "
    b"/Resources << /Font << /F1 7 0 R >> /XObject << /Im1 8 0 R >> >> >>",
    b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 6 0 R "
    b"/Resources << /Font << /F1 7 0 R >> >> >>",
    b"<< /Length %d >>\nstream\n" % len(page1) + page1 + b"endstream",
    b"<< /Length %d >>\nstream\n" % len(page2) + page2 + b"endstream",
    b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
    b"<< /Type /XObject /Subtype /Image /Width 16 /Height 16 /ColorSpace /DeviceRGB "
    b"/BitsPerComponent 8 /Length %d >>\nstream\n" % len(image) + image + b"\nendstream",
]
out = bytearray(b"%PDF-1.4\n")
offsets = []
for n, body in enumerate(objects, 1):
    offsets.append(len(out))
    out += b"%d 0 obj\n" % n + body + b"\nendobj\n"
xref = len(out)
out += b"xref\n0 %d\n0000000000 65535 f \n" % (len(objects) + 1)
for o in offsets:
    out += b"%010d 00000 n \n" % o
out += b"trailer\n<< /Size %d /Root 1 0 R >>\nstartxref\n%d\n%%%%EOF\n" % (len(objects) + 1, xref)
open(sys.argv[1], "wb").write(out)
