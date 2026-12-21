from PIL import Image, ImageDraw
import random
W, H = 240, 300
img = Image.new("RGBA", (W, H), (0, 0, 0, 0))
d = ImageDraw.Draw(img)
d.rounded_rectangle([2, 2, W - 3, H - 3], radius=12, fill=(18, 54, 46, 255), outline=(8, 26, 22, 255), width=2)
d.rectangle([2, 8, 24, H - 9], fill=(13, 43, 36, 255))
for x in (19, 22):
    d.line([x, 18, x, H - 18], fill=(196, 158, 78, 150), width=1)
random.seed(7)
for _ in range(2600):
    x = random.randint(6, W - 7); y = random.randint(6, H - 7)
    if 48 <= x <= 220 and 58 <= y <= 242:
        continue
    a = random.randint(8, 26)
    c = (244, 230, 192, a) if random.random() < 0.5 else (0, 0, 0, a)
    d.point((x, y), fill=c)
gold = (203, 164, 82, 255)
d.rounded_rectangle([10, 12, W - 12, H - 14], radius=8, outline=gold, width=2)
d.rounded_rectangle([16, 19, W - 18, H - 21], radius=5, outline=(203, 164, 82, 150), width=1)
x, y, w, h = 64, 66, 112, 168
d.rectangle([x - 6, y - 6, x + w + 5, y + h + 5], fill=(8, 28, 24, 255))
d.rectangle([x - 4, y - 4, x + w + 3, y + h + 3], outline=gold, width=2)
d.rectangle([x, y, x + w - 1, y + h - 1], fill=(255, 0, 255, 255))
for cx, cy, sx, sy in ((50, 52, 1, 1), (190, 52, -1, 1), (50, 248, 1, -1), (190, 248, -1, -1)):
    d.line([cx, cy, cx + 12 * sx, cy], fill=gold, width=2)
    d.line([cx, cy, cx, cy + 12 * sy], fill=gold, width=2)
d.line([40, 262, W - 34, 262], fill=gold, width=2)
d.line([56, 270, W - 50, 270], fill=(203, 164, 82, 160), width=1)
d.rounded_rectangle([26, H - 12, W - 18, H - 4], radius=3, fill=(224, 211, 176, 255), outline=(158, 134, 92, 255), width=1)
for yy in (H - 9, H - 7, H - 5):
    d.line([30, yy, W - 22, yy], fill=(188, 168, 128, 180), width=1)
ribbon = [(180, 2), (194, 2), (194, 64), (187, 54), (180, 64)]
d.polygon(ribbon, fill=(176, 48, 38, 255))
d.line([180, 2, 180, 62], fill=(128, 30, 24, 255), width=1)
d.line([192, 2, 192, 60], fill=(220, 92, 72, 180), width=1)
d.ellipse([36, 272, 52, 288], fill=(10, 32, 27, 255), outline=(203, 164, 82, 180))
img.save("D:/workspace/linkslot/crates/slot-ui/assets/ons_cart.png")
back = Image.new("RGBA", (360, 450), (0, 0, 0, 0))
bd = ImageDraw.Draw(back)
bd.rounded_rectangle([3, 3, 356, 446], radius=18, fill=(18, 54, 46, 255), outline=(8, 26, 22, 255), width=3)
bd.rectangle([3, 12, 38, 438], fill=(13, 43, 36, 255))
bd.rounded_rectangle([54, 48, 322, 372], radius=10, fill=(13, 42, 35, 255), outline=(203, 164, 82, 255), width=3)
bd.line([54, 392, 322, 392], fill=(203, 164, 82, 220), width=2)
bd.polygon([(270, 3), (292, 3), (292, 96), (281, 80), (270, 96)], fill=(176, 48, 38, 255))
back.save("D:/workspace/linkslot/crates/slot-ui/assets/ons_slot_back.png")
print("ok")
