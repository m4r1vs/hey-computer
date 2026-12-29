"""The weather out of Marius's own photos: cropped and graded, and nothing painted in.

    python3 photos.py <folder of the photos> <folder for the pictures> [names]

Python with numpy, pillow and pillow-heif. The photos are not in the repository, and three of them
say where they were taken: only pixels leave this script, no profile and no metadata.
"""
import io
import os
import sys
from typing import NamedTuple

import numpy as np
import pillow_heif
from PIL import Image, ImageCms, ImageOps

pillow_heif.register_heif_opener()
SIZE = (1456, 760)


class Photo(NamedTuple):
    file: str
    # The crop in parts of the photo: its left, its top and its width. The height follows.
    left: float
    top: float
    width: float
    # Over 1 is darker, in the middle more than at the ends.
    gamma: float = 1
    # What white becomes. Words are white too.
    white: float = 1
    contrast: float = 1
    color: float = 1
    # How much light a graduated filter takes away at the left and below, where the words are.
    shade: float = 0


# Words stand at the left and below, so what a photo is about is above them or at the right. A
# narrow card shows some 0.22 to 0.92 of the width, a wide one 0.08 to 0.92 of the height.
SCENES = {
    "sun": Photo("clear-sky.jpg", 0, 0.2, 1, gamma=1.25, white=0.92, color=1.15),
    "partly": Photo("party-cloudy.heif", 0, 0.17, 0.82, gamma=1.3, white=0.92),
    "dusk": Photo("dusk.heif", 0, 0.12, 1),
    "night": Photo("clear-sky-nights-stars.jpg", 0, 0.3, 1, gamma=1.4, white=0.9, color=0.95),
    "fog": Photo("fog.jpg", 0, 0.1, 0.86, white=1.22, color=0.6, shade=0.78),
    "rain": Photo("rain.JPG", 0, 0.12, 1, gamma=1.3),
    "snow": Photo("snow.jpg", 0, 0.245, 0.88, white=1.36, shade=0.88),
    # Smaller than the picture by a hundredth. No other crop has more.
    "storm": Photo("thunder.jpg", 0, 0, 1),
    "drizzle": Photo("drizzle.heif", 0.2, 0.24, 0.8, white=1.14, shade=0.78),
    "gale": Photo("storm.heif", 0.07, 0.01, 0.93, gamma=1.2, white=0.82),
    "fog_night": Photo("fog-night.heif", 0.105, 0.03, 0.895),
    "snow_sun": Photo("snow-clear-sky.png", 0.115, 0, 0.884, gamma=1.3, white=0.88),
    "snow_night": Photo("snowstorm-night.png", 0.115, 0, 0.884),
    # Without the ship: it would lie under the words.
    "cloud": Photo("overcast.jpg", 0.37, 0.22, 0.63, gamma=1.2, white=0.94, color=0.75, shade=0.62),
    "cloud_night": Photo("overcast-night.jpg", 0.12, 0.09, 0.88),
    "rain_night": Photo("rain-night", 0, 0.12, 1, gamma=1.15, shade=0.8),
}


def read(path):
    """Upright, and in sRGB."""
    photo = ImageOps.exif_transpose(Image.open(path))
    profile = photo.info.get("icc_profile")
    photo = photo.convert("RGB")
    if profile:
        profile = ImageCms.ImageCmsProfile(io.BytesIO(profile))
        photo = ImageCms.profileToProfile(photo, profile, ImageCms.createProfile("sRGB"))
    return photo


def box(photo, size):
    """The crop in pixels of a photo of `size`."""
    width = photo.width * size[0]
    height = width * SIZE[1] / SIZE[0]
    left, top = photo.left * size[0], photo.top * size[1]
    assert left + width <= size[0] + 1 and top + height <= size[1] + 1, f"{photo.file}: outside of the photo"
    return left, top, min(left + width, size[0]), min(top + height, size[1])


def filtered(a, shade):
    """Light alone, so in linear light: all of it at the right above, the least at the left below."""
    height, width = a.shape[:2]
    y, x = np.mgrid[0:height, 0:width].astype(np.float32) / np.array([height, width], np.float32)[:, None, None]
    # Eased at both ends, or the eye would see where it begins.
    t = np.clip((0.66 * (1 - x) + 0.34 * y - 0.16) / 0.52, 0, 1)
    left = 1 - shade * t * t * (3 - 2 * t)
    linear = np.where(a <= 0.04045, a / 12.92, ((a + 0.055) / 1.055) ** 2.4) * left[..., None]
    return np.where(linear <= 0.0031308, linear * 12.92, 1.055 * linear ** (1 / 2.4) - 0.055)


def grade(picture, photo):
    a = np.asarray(picture, np.float32) / 255
    a = np.clip((a - 0.5) * photo.contrast + 0.5, 0, 1) ** photo.gamma * photo.white
    gray = (a @ np.array([0.2126, 0.7152, 0.0722], np.float32))[..., None]
    a = np.clip(gray + (a - gray) * photo.color, 0, 1)
    if photo.shade:
        a = filtered(a, photo.shade)
    # Made anew, so that it knows nothing of the file it is from.
    return Image.fromarray((a * 255 + 0.5).astype("uint8"))


def make(folder, photo):
    whole = read(os.path.join(folder, photo.file))
    return grade(whole.resize(SIZE, Image.LANCZOS, box(photo, whole.size)), photo)


if __name__ == "__main__":
    folder, out, names = sys.argv[1], sys.argv[2], sys.argv[3:]
    os.makedirs(out, exist_ok=True)
    for name, photo in SCENES.items():
        if not names or name in names:
            make(folder, photo).save(os.path.join(out, f"{name}.webp"), quality=86, method=6)
