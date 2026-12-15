from PIL import Image, ImageDraw
from math import sin, cos, exp
from pathlib import Path
import sys
a=Path(sys.argv[1])
im=Image.new("RGB",(384,384),(255,255,255))
d=ImageDraw.Draw(im)
d.polygon([(76,181),(79,74),(154,130),(230,130),(305,74),(307,181)],fill=(8,8,9))
d.ellipse((66,122,318,304),fill=(8,8,9))
d.ellipse((119,191,143,218),fill=(255,255,255))
d.ellipse((241,191,265,218),fill=(255,255,255))
d.polygon([(183,234),(201,234),(192,244)],fill=(255,255,255))
im.save(a/'桌面猫咪.jpg',quality=95,optimize=True)
icon=Image.new("RGBA",(256,256)); d=ImageDraw.Draw(icon)
d.rounded_rectangle((14,14,242,242), radius=54, fill=(23,49,71))
d.ellipse((150,63,184,97),fill=(239,223,174))
d.polygon([(34,180),(94,89),(132,132),(156,114),(222,180)],fill=(130,183,199))
d.polygon([(34,180),(116,139),(164,152),(222,180),(222,195),(34,195)],fill=(64,122,151))
icon.save(a/'isle.ico', sizes=[(16,16),(32,32),(48,48),(64,64),(128,128),(256,256)])

