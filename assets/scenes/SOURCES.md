# Scenes

The pictures a card can name in `cover.scene`. 1456 × 760, WebP, the same files on every host.

© Marius Niveri, all rights reserved. Not covered by the licence of anything else in this
repository.

| Scene | Photo |
| --- | --- |
| sun | clear-sky.jpg |
| partly | party-cloudy.heif |
| dusk | dusk.heif |
| night | clear-sky-nights-stars.jpg |
| fog | fog.jpg |
| fog_night | fog-night.heif |
| drizzle | drizzle.heif |
| rain | rain.JPG |
| gale | storm.heif |
| storm | thunder.jpg |
| snow | snow.jpg |
| snow_sun | snow-clear-sky.png |
| snow_night | snowstorm-night.png |
| cloud | overcast.jpg |
| cloud_night | overcast-night.jpg |
| rain_night | rain-night |

`source/photos.py` changes crop, light, contrast and color only, and leaves out all metadata. The
photos themselves are not in the repository.

## No others

A card has a picture only if it is the picture of what the card shows: no stock photos, and nothing
that only fills the head. A recipe has the photo of its page or none.

## To make them again

Python with numpy, pillow and pillow-heif, then
`source/photos.py <folder of the photos> assets/scenes`.
