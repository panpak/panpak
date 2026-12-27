# The picture of an app as a PNG of 512 pixels: standard input to standard output. panpak/src/app_icon.rs runs it closed: no network, no file but the ones of the system.
import sys, zlib, xml.parsers.expat
try:
    import gi
except ImportError:
    sys.exit(3)
try:
    gi.require_version('GdkPixbuf', '2.0')
    from gi.repository import GdkPixbuf
except (ImportError, ValueError):
    sys.exit(4)
data = sys.stdin.buffer.read()
if data[:2] == b'\x1f\x8b':
    z = zlib.decompressobj(31)
    data = z.decompress(data, 4 << 20)
    if not z.eof or data[:4] == b'\x89PNG':
        sys.exit('larger than 4 MiB once inflated, cut, or not an SVG')
if data[:4] != b'\x89PNG':
    if not any('image/svg+xml' in f.get_mime_types() for f in GdkPixbuf.Pixbuf.get_formats()):
        sys.exit(5)
    # A mask in the units of the drawing that says no size: the standard cuts it to the area around the icon, and what was moved away is lost. It gets a hundred times the icon.
    at, box = [], []
    def start(name, a):
        if not box:
            view = a.get('viewBox', '0 0 512 512').replace(',', ' ').split()
            box[:] = map(float, view)
        if name == 'http://www.w3.org/2000/svg mask' and a.get('maskUnits') == 'userSpaceOnUse' and not {'x', 'y', 'width', 'height'} & set(a):
            at.append(parser.CurrentByteIndex)
    parser = xml.parsers.expat.ParserCreate(namespace_separator=' ')
    parser.StartElementHandler = start
    try:
        parser.Parse(data, True)
        x, y, w, h = box
        side = 100 * max(w, h)
        for i in reversed(at if data[:2] not in (b'\xff\xfe', b'\xfe\xff') else []):
            i += len(data[i:].split(None, 1)[0])
            data = data[:i] + b' x="%f" y="%f" width="%f" height="%f"' % (x + w / 2 - side / 2, y + h / 2 - side / 2, side, side) + data[i:]
    except Exception:
        pass  # As it is: what draws it says what is wrong.
loader = GdkPixbuf.PixbufLoader()
def fit(loader, w, h):
    k = 512 / max(w, h, 1)
    loader.set_size(max(1, round(w * k)), max(1, round(h * k)))
loader.connect('size-prepared', fit)
loader.write(data)
loader.close()
picture = loader.get_pixbuf().add_alpha(False, 0, 0, 0)
out = GdkPixbuf.Pixbuf.new(GdkPixbuf.Colorspace.RGB, True, 8, 512, 512)
out.fill(0)
w, h = picture.get_width(), picture.get_height()
picture.copy_area(0, 0, w, h, out, (512 - w) // 2, (512 - h) // 2)
if not any(out.get_pixels()[3::4]):
    sys.exit('it draws nothing')
sys.stdout.buffer.write(out.save_to_bufferv('png', [], [])[1])
