"""Open this file in Zed: every color below should get a swatch.
Put the cursor on one and press Ctrl+. for "Convert color to ..." actions.
"""

# Hex strings (3, 4, 6, 8 digits)
PRIMARY = "#1e90ff"
ACCENT = '#f0a'
OVERLAY = "#00000080"
SHOUT = "#FF6347"

# CSS-style functions inside strings
STYLE = "color: rgb(34, 139, 34); background: rgba(255, 215, 0, 0.5);"
MODERN = "rgb(255 0 0 / 50%)"

# Tuples (pygame / PIL / OpenCV style) and int literals (discord.py style)
WHITE = (255, 255, 255)
SEMI_RED = (255, 0, 0, 128)
HALF_BLUE = (0, 0, 255, 0.5)
EMBED_COLOR = 0x5865F2

# Colors in comments work too: the brand teal is #008080.

# Not colors: calls, issue refs, short tuples
print(1, 2, 3)  # see #1234
size = (640, 480)
