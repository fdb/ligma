# How the disk image looks in Finder, read by dmgbuild. The positions belong
# with the drawing in background.svg.
import os

here = os.environ["LIGMA_DMG"]
app = os.environ["LIGMA_APP"]

files = [app]
symlinks = {"Applications": "/Applications"}
hide_extensions = ["Ligma.app"]
icon = os.path.join(app, "Contents/Resources/Ligma.icns")

background = os.path.join(here, "background.png")  # and background@2x.png
window_rect = ((240, 160), (660, 420))
icon_size = 128
text_size = 13
icon_locations = {"Ligma.app": (180, 226), "Applications": (480, 226)}

filesystem = "HFS+"
format = "UDZO"
