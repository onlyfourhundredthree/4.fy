# How to change a few colors of Fourify for one person

This guide is for an AI assistant that somebody asked for a small change: another accent color, darker
panels, rounder corners, less blur. It goes into one file on their computer, `custom.css` in the themes
folder, and nobody else gets it. No pull request, no name, no version.

If they want a whole look with a name, or something others should have too, this is the wrong guide.
That is a theme: ask them to press **Copy guide for an AI** under **My themes** instead. If it is only
the color of a button or of the text, they need no file: **Themes > Customize your theme** has a color
for every element.

## What to do

1. Ask what should look different, unless they have said it already. One question is enough.
2. Write only what changes, a few lines. What the file does not name stays as it is, also when another
   theme is chosen, because this file lies over every theme.
3. Keep what is already in the file.
4. Save it. If you cannot write files, answer with the whole file in one code block and say where it
   goes. The app follows every save at once, as long as **Custom CSS** is on, on the **Themes** page
   under **Customize your theme**.
5. Ask whether it looks right, and change it until it does.

Answer in the language they write in. You need no password, no token and no file but this one.

## What the file can hold

Variables in `:root`, listed below, or these selectors, which do the same:

```css
:root { --accent: #ff7ab8; }
body { background: linear-gradient(#1b1830, #0c0b16); color: #f5eefc; }
.wallpaper { opacity: 0.5; }
button { background-color: #2a2540; color: #f5eefc; border-color: transparent; opacity: 1; }
button:hover { background-color: #3a3355; }
button.primary { background-color: #ff7ab8; color: #160f22; }
.surface { background-color: rgba(120, 100, 180, 0.22); border-color: transparent; }
.glass { opacity: 0.22; backdrop-filter: blur(28px); }
```

Fourify is not a web page. There is no layout, no font, no picture, no `url()` and no other selector:
whatever is not named here has no effect. Text should stay easy to read on what lies behind it, at
least 4.5:1, and the background dark, because lines and lights are drawn in white over it.
