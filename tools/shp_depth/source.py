"""Read explicitly named retail MIX members or loose SHPs, then composite at native resolution."""
import ctypes
import ctypes.util
import hashlib
import io
import struct
import sys
import zlib
from pathlib import Path

import numpy as np
from PIL import Image


def read_n(stream, size):
    data = stream.read(size)
    if len(data) != size:
        raise ValueError("Truncated game asset")
    return data


def mix_hash(name):
    raw = name.upper().encode("ascii")
    n = len(raw) % 4
    if n:
        raw += bytes([n]) + bytes([raw[-n]]) * (3-n)
    return zlib.crc32(raw)


def blowfish_reader(block):
    # Header format and public modulus follow Oreo/src/assets/mix_crypto.rs.
    modulus = int("51bcda086d39fce4565160d651713fa2e8aa54fa6682b04aabdd0e6af8b0c1e6d1fb4f3daa437f15",16)
    plain = b"".join(pow(int.from_bytes(block[k:k+40],"little"),65537,modulus)
                     .to_bytes(40,"little")[:39] for k in (0,40))
    key = plain[:56]
    try:
        from Crypto.Cipher import Blowfish
        return Blowfish.new(key,Blowfish.MODE_ECB).decrypt
    except ImportError:
        dlls = sorted((Path(sys.executable).parent/"DLLs").glob("libcrypto*.dll"))
        lib = ctypes.CDLL(str(dlls[0]) if dlls else ctypes.util.find_library("crypto"))
        state = (ctypes.c_uint32 * (18+1024))()
        lib.BF_set_key.argtypes = (ctypes.c_void_p,ctypes.c_int,ctypes.c_char_p)
        lib.BF_ecb_encrypt.argtypes = (ctypes.c_char_p,ctypes.c_char_p,ctypes.c_void_p,ctypes.c_int)
        lib.BF_set_key(state,len(key),key)
        def decode(data):
            result = ctypes.create_string_buffer(len(data))
            for ix in range(0,len(data),8):
                lib.BF_ecb_encrypt(data[ix:ix+8],ctypes.cast(ctypes.byref(result,ix),ctypes.c_char_p),state,0)
            return result.raw
        return decode


def member(stream, name):
    marker,flags = struct.unpack("<HH",read_n(stream,4))
    if marker:
        stream.seek(0)
    if not marker and flags & 2:
        decode = blowfish_reader(read_n(stream,80))
        first = decode(read_n(stream,8))
        count = struct.unpack_from("<H",first)[0]
        size = (6+12*count+7)//8*8
        header = first+decode(read_n(stream,size-8))
    else:
        header = read_n(stream,6)
        count = struct.unpack_from("<H",header)[0]
        header += read_n(stream,12*count)
    base = stream.tell()
    wanted = mix_hash(name)
    for ident,offset,size in struct.iter_unpack("<III",header[6:6+12*count]):
        if ident == wanted:
            stream.seek(base+offset)
            return read_n(stream,size)
    raise KeyError(name)


def asset(root, spec):
    path,*names = spec.split("::")
    with (root/path).open("rb") as stream:
        if not names:
            return stream.read()
        data = member(stream,names[0])
    for name in names[1:]:
        data = member(io.BytesIO(data),name)
    return data


def shp_frame(data, frame):
    marker,width,height,count = struct.unpack_from("<4H",data)
    if marker or not 0<=frame<count or len(data)<8+24*count:
        raise ValueError("Invalid SHP(TS) header or selected frame")
    x,y,w,h,style = struct.unpack_from("<4HB",data,8+24*frame)
    start, = struct.unpack_from("<I",data,28+24*frame)
    if x+w>width or y+h>height or width*height>16777216:
        raise ValueError("SHP frame exceeds its canvas")
    canvas = np.zeros((height,width),np.uint8)
    rect = canvas[y:y+h,x:x+w]
    if w and h:
        if not start or start>=len(data):
            raise ValueError("Invalid SHP pixel offset")
        if style & 2:
            stream = io.BytesIO(data)
            stream.seek(start)
            for row in rect:
                length, = struct.unpack("<H",read_n(stream,2))
                if length<2:
                    raise ValueError("Invalid SHP scanline length")
                line = iter(read_n(stream,length-2))
                pos = 0
                while pos < w:
                    value = next(line)
                    if value:
                        row[pos] = value
                        pos += 1
                    else:
                        pos += next(line)
        else:
            rect[:] = np.frombuffer(data,dtype=np.uint8,count=w*h,offset=start).reshape(h,w)
    return canvas, dict(frame=frame,frame_count=count,rect=[x,y,w,h],canvas=[width,height])


def compose(root, recipe):
    palette_data = asset(root,recipe["palette"])
    p = np.frombuffer(palette_data,np.uint8).reshape(256,3)
    if p.max()>63:
        raise ValueError("Expected a six-bit Westwood palette")
    colors = (p<<2) | (p>>4)
    target = Image.new("RGBA",tuple(recipe["canvas"]))
    entries = []
    for layer in recipe["layers"]:
        data = asset(root,layer["source"])
        indices,info = shp_frame(data,int(layer["frame"]))
        rgba = Image.fromarray(colors[indices]).convert("RGBA")
        rgba.putalpha(Image.fromarray(np.uint8(indices!=0)*255))
        dx,dy = layer.get("offset",[0,0])
        x = (target.width-rgba.width)//2+dx
        y = (target.height-rgba.height)//2+dy
        box = rgba.getbbox()
        if box and not (box[0]+x>=0 and box[1]+y>=0 and box[2]+x<=target.width and box[3]+y<=target.height):
            raise ValueError("Compositing would clip a visible SHP layer")
        target.alpha_composite(rgba,(x,y))
        entries.append(dict(**info,source=layer["source"],paste=[x,y],sha256=hashlib.sha256(data).hexdigest()))
    if not target.getbbox():
        raise ValueError("Empty SHP composite")
    return target,dict(palette=recipe["palette"],palette_sha256=hashlib.sha256(palette_data).hexdigest(),layers=entries)
