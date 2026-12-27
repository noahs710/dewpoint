from PIL import Image, ImageChops, ImageStat, ImageDraw
from pathlib import Path
import argparse,json
p=argparse.ArgumentParser();p.add_argument('reference');p.add_argument('candidate');p.add_argument('out');a=p.parse_args()
r=Image.open(a.reference).convert('RGB'); c=Image.open(a.candidate).convert('RGB'); out=Path(a.out);out.mkdir(parents=True,exist_ok=True)
if r.size!=c.size: raise SystemExit(f'Viewport mismatch: {r.size} versus {c.size}; compare only matched captures')
w,h=r.size; d=ImageChops.difference(r,c)
regions={'full':(0,0,w,h),'sidebar':(0,0,int(w*.179),h),'topbar':(int(w*.179),0,w,int(h*.104)),'content':(int(w*.179),int(h*.104),w,h)}
measures={label:{'mean_abs_rgb':ImageStat.Stat(d.crop(box)).mean,'root_mean_square_rgb':ImageStat.Stat(d.crop(box)).rms} for label,box in regions.items()}
pair=Image.new('RGB',(w,h+36),'#11121b'); print_name=('Original egui','Native Rune preview');
# Scaled side-by-side visual, untouched original captures stay on disk.
thumb_w=w//2;thumb_h=round(h*thumb_w/w); pair=Image.new('RGB',(w,thumb_h+40),'#11121b'); draw=ImageDraw.Draw(pair)
for i,im in enumerate((r,c)):
 draw.text((12+i*thumb_w,10),print_name[i],fill='white');pair.paste(im.resize((thumb_w,thumb_h),Image.Resampling.LANCZOS),(i*thumb_w,40))
pair.save(out/'comparison.png');d.point(lambda x:min(255,x*3)).save(out/'difference-amplified.png')
(out/'metrics.json').write_text(json.dumps({'dimensions':[w,h],'regions':measures,'note':'Diagnostic only; differing text rasterizers and dynamic states do not imply appearance or functional parity.'},indent=2))
print(json.dumps(measures))
