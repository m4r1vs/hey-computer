# Scenes

The pictures a card can name in `cover.scene`. 1456 × 760, WebP, the same files on every host.

The skies are views of panoramas from [Poly Haven](https://polyhaven.com/hdris), all
[CC0](https://polyhaven.com/license), graded by `source/skies.py`. What is said to be drawn, the
script draws.

| Scene | Panorama | Drawn |
| --- | --- | --- |
| sun | kloofendal_43d_clear_puresky | |
| partly | kloofendal_48d_partly_cloudy_puresky | |
| cloud | cedar_bridge | |
| fog | misty_pines | |
| dusk | belfast_sunset_puresky | |
| rain | overcast_soil_puresky | the lights of a street, drops on a window |
| storm | overcast_soil_puresky | lightning |
| snow | snowy_park_01 | flakes |
| night | rogland_clear_night | |
| night_cloud | solitude_night | |
| night_rain | vignaioli_night | drops on a window |

`citrus`, `berry`, `herb`, `grain`, `cocoa` and `sea`, for a recipe without a photo, are drawn
entirely by `source/kitchen.py`: the light of a window on a painted wall.

To make them again (Python with numpy, scipy and pillow), put the tonemapped JPGs into
`$SCENES_WORK/pano`, run both scripts and convert with `cwebp -q 80`.
