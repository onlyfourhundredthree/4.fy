# How to make a theme for Fourify

This guide is for an AI assistant that somebody asked for a theme, and for people who write one
themselves. Fourify is a desktop app that plays Spotify. There are two kinds of files, and both are for
everyone: a finished one is proposed as a pull request, and once that is merged, all listeners find it on
the **Themes** page of the app with the name of its author.

- A **theme** decides how the app looks. It starts from one of the two versions of the interface, changes
  its shape, such as corners, gaps, sizes and glass, and may bring its own colors along. It stands under
  **Appearance** on the Themes page.
- A **color theme** only changes colors. It stands under **Colors** there, goes with every theme, and
  listeners switch between them.

This text comes with the app, and a test compares it with what the app reads, so it always fits the
version it was copied from. Whatever is not named here has no effect.

The way there: ask, write, look, propose. Answer in the language the person writes in.

## 1. Ask first

Do not start with ideas of your own. Ask this in one message, and leave out what you know already:

- **A theme or only colors?** Say what the difference is.
- **What is it about?** A mood, a place, a season, a film, a picture, an app they like, or a palette that
  exists.
- For a theme: **which version does it start from**, Liquid Glass (panels of glass over the cover of the
  song) or Spotify (flat panels)? **What should be different?** Sharp or round, tight or airy, large or
  small covers, clear or milky glass.
- **Which colors must be in it**, and which must not? One main color is enough. A theme can also use a
  color theme that is there already, or leave the colors as they are.
- **What should it be called?**
- **What is their user name on GitHub?** It is shown under the theme with their picture. `gh api user`
  knows it when they are signed in.
- **Is it for everyone?** If it stays with them, stop after step 3. If they only want one or two things
  changed, this is the wrong guide: **Themes > Only for you > Copy guide for an AI** has the right one.

If they say "surprise me", decide yourself and tell them the idea in one sentence before you write.
Look through the other files in [`themes`](https://github.com/onlyfourhundredthree/4.fy/tree/main/themes)
too: a new one needs a name of its own and should not look like one of them.

If they want something that is not listed below, such as a picture in the background, another font or a
button in another place, say that a theme cannot do it yet. They can ask for it in an
[issue](https://github.com/onlyfourhundredthree/4.fy/issues). Do not change the code of the app for a theme.

## 2. What you need

| What | Why | Without it |
| --- | --- | --- |
| The themes folder on their computer | To save the file. **Themes > Open folder** shows it | Answer with the whole file in one code block. They save it as `name.css` and drop it on the window |
| Fourify, open and signed in, with a song on | To see the theme on real pages | Ask them to open it |
| A look at its window, by screenshots or control of the computer | To judge the result | Ask them for screenshots of the pages in step 3 |
| GitHub, by `gh` or a browser they are signed in to | To propose the theme | They press **Suggest for everyone** on the page of the theme, which opens GitHub with the file filled in |

You need nothing from their Spotify account. Never ask for a password, a token or a code, and do not
open the other files Fourify keeps next to the themes folder.

## 3. Write it, and look at it

Either kind is one CSS file with a comment in front and variables in `:root`. Fourify does not draw a web
page: there are no elements to select, no layout, no fonts, no images, no `url()`, no `@import`, no
scripts.

A theme has a line with `@base`, and that is what makes it one:

```css
/**
 * @name Night Drive
 * @author your name
 * @description One or two sentences about it.
 * @version 1.0.0
 * @base glass
 * @colors tokyo-night
 */
:root {
  --radius: 14px;
  --button-radius: 10px;
  --cover-radius: 4px;
  --gap: 8px;
  --cover-size: 180px;
  --glass-tint: 0.34;
}
```

A color theme has none, and only names colors:

```css
/**
 * @name Neon Rain
 * @author your name
 * @description One or two sentences about it.
 * @version 1.0.0
 */
:root {
  --bg-top: #1b1830;
  --bg-bottom: #0c0b16;
  --bg-glow: rgba(255, 90, 160, 0.22);

  --accent: #ff7ab8;
  --text: #f5eefc;
  --muted: #b3a8c9;
  --faint: #83799b;
  --ink: #160f22;

  --surface-bg: rgba(120, 100, 180, 0.22);
  --surface-border: rgba(255, 255, 255, 0.08);

  --button-active-bg: #ff7ab8;
  --button-active-color: #160f22;
  --play-bg: #ff7ab8;
  --play-color: #160f22;
}
```

- `@name` has up to 32 letters. The file has the same name in small letters with hyphens:
  `night-drive.css`.
- `@author` is a user name on GitHub, without `@`.
- `@description` says what it is about, in one or two sentences and up to 300 letters.
- `@version` starts at `1.0.0` and grows with every change that is proposed.
- `@base` is `glass` for Liquid Glass or `spotify` for Spotify. The theme is only shown on this version.
- `@colors` is for a theme that comes with a color theme from the gallery: the name of its file without
  `.css`.

**The colors a theme comes with.** There are three ways, and the author decides:

1. Leave them out. The version keeps its usual colors, and so does what the listener chose.
2. Name a color theme with `@colors`. That is the best way when one of them fits, or when you propose your
   own together with the theme, as a second file in the same pull request.
3. Write color variables into the theme itself. They lie over those of `@colors`, if there is that too.

With 2 or 3 the colors are put on together with the theme, and **Default** under **Colors** stands
for them. Listeners can still choose another color theme: it takes the place of all colors of the theme,
and the shape stays.

**The background.** In Liquid Glass the blurred cover of the song lies over the background of a theme by
default. **Background of the window > From the theme** on the Themes page shows the one of the theme. In
the Spotify version the gaps between the panels have the color of `--bg-top`, and the panels that of
`--surface-bg` over it.

Save the file in the themes folder. It appears on the Themes page at once, and a press puts it on. From
then on the app changes with every save. A press on the one that is on, or a right click, opens its page.
That page lists lines without effect and colors that are hard to read, and so does the Themes page under
**Suggest a theme**. Nothing may be left there.

The sliders under **Settings > Glass** lie over the theme. If they were moved, press **Default** there
before you judge it.

Then look at these: **Home**, a **playlist** with a song playing, the **lyrics**, the **queue**, a
**menu** by right click, the **settings**, and the window at its smallest size. Look at a color theme in
both versions and with the background from the theme. Ask yourself:

- Is every line of text easy to read, the grey ones too?
- Does the song that is playing stand out in its list?
- Can the main button be told from the others?
- Does nothing touch or cover something else?
- Is it still what they asked for?

Show it to them, and go on when they like it.

## All variables

Every variable may be left out, and then that part stays as the version has it.

### Shape, not in a color theme

Sizes are in `px`. A value beyond the two ends is cut.

| Variable | Value | What it changes | Liquid Glass | Spotify |
| --- | --- | --- | --- | --- |
| `--radius` | 0 to 42 | Corners of the panels. Spotify goes up to 24. | 20 | 8 |
| `--button-radius` | 0 to 24 | Corners of buttons and chips. 24 is fully round. The play button is always a circle. | 24 | 24 |
| `--cover-radius` | 0 to 40 | Corners of a cover in a row of covers. Others follow by their size. | 8 | 6 |
| `--gap` | 4 to 28 | Space around and between the panels. | 12 | 8 |
| `--library-width` | 240 to 420 | Width of the library until the listener drags its edge. | 304 | 320 |
| `--row-height` | 38 to 72 | Height of a song in a list. | 52 | 50 |
| `--cover-size` | 110 to 260 | Width of a cover in a row of covers. | 155 | 155 |
| `--cover-space` | 8 to 40 | Space between those covers. | 18 | 20 |
| `--blur` | pixels | Blur behind the glass. | 28 | none |
| `--refraction` | 0 to 2, without `px` | How much the edges of the glass bend what is behind them. | 1 | none |
| `--edge-light` | 0 to 2, without `px` | How bright the edges of the glass shine. | 1 | none |

### Colors, in both kinds

Colors are `#rgb`, `#rrggbb`, `#rrggbbaa`, `rgb()`, `rgba()`, `hsl()` or `hsla()`.

| Variable | Value | What it colors |
| --- | --- | --- |
| `--bg-top` | color | Top of the window. The gaps between panels in the Spotify version. |
| `--bg-bottom` | color | Bottom of the window, Liquid Glass. |
| `--bg-color` | color or `linear-gradient(a, b)` | Both of them at once. |
| `--bg-glow` | color | A soft light at the top right, Liquid Glass. |
| `--wallpaper-opacity` | 0 to 1 | How much of the blurred cover is seen over the background of the theme, Liquid Glass. Nothing of it without this. |
| `--bg-overlay-opacity` | 0 to 1 | How much that cover is darkened, 1 is usual. |
| `--accent` | color | The current song and whatever is on. Liquid Glass takes a color from the cover without it. |
| `--text` | color | Titles and names. |
| `--muted` | color | Second lines: artists, notes. |
| `--faint` | color | The least important text. |
| `--ink` | color | Words on a chip filled with `--text`, so nearly the background. |
| `--surface-bg` | color or `linear-gradient(a, b)` | Cards and lines on the glass. The panels of the Spotify version. Best half transparent. |
| `--surface-border` | color | The edge of cards. |
| `--surface-opacity` | 0 to 1 | Opacity of both. |
| `--button-bg` | color or `linear-gradient(a, b)` | Buttons. Without it the buttons of Liquid Glass are a light veil that fits every background, which looks best. |
| `--button-bg-bottom` | color | The lower end of that. |
| `--button-hover-bg` | color | A button under the pointer, together with `--button-bg`. |
| `--button-color` | color | Words on buttons. |
| `--button-border` | color | The edge of buttons, together with `--button-bg`. |
| `--button-opacity` | 0 to 1 | Opacity of buttons. |
| `--button-active-bg` | color or `linear-gradient(a, b)` | The main button of a page or dialog. |
| `--button-active-color` | color | Words on it. |
| `--play-bg` | color or `linear-gradient(a, b)` | The round play button. |
| `--play-color` | color | The sign on it. |
| `--icon-color` | color | Icons, `--muted` otherwise. |
| `--icon-hover-bg` | color | The circle behind an icon under the pointer. |
| `--glass-tint` | 0 to 1 | From clear to milky glass, 0.22 is usual. `--glass-opacity` is an older name for it. |

Other names are fine when `var()` uses them, such as `--pink: #ff7ab8; --accent: var(--pink);`.

## Rules

A test checks these, and a file that breaks one cannot join the gallery:

1. The background is dark. Lines and lights are drawn in white over it, so a light theme does not
   work.
2. `--text` has a contrast of at least 4.5:1 against the background, the panels and the cards.
3. `--muted`, `--accent`, `--icon-color`, `--button-color` and the pairs `--button-active-color` on
   `--button-active-bg` and `--play-color` on `--play-bg` have at least 3:1.
4. Nothing in the file is without effect, no size is beyond its ends, and a color theme has no variables
   of the shape.
5. `@colors` names a color theme that is in the gallery or in the same pull request.
6. The file is not larger than 16 KB.

And some advice:

- A theme needs one idea that shows in several places. Sharp corners look right when the panels, the
  buttons and the covers all have them.
- Large `--radius` wants a large `--gap`, and the other way round.
- Take three or four colors that belong together: a dark one, one a little lighter for the cards, a
  bright one for `--accent`, and maybe a second bright one for `--play-bg`.
- Give `--muted` and `--faint` a touch of the color of the background instead of plain grey.
- Keep `--bg-bottom` darker than `--bg-top`, and `--bg-glow` below 0.35.
- Leave `--wallpaper-opacity` out, or keep it at 0.1 or less. Covers have any color, and more of them
  hides the colors of the theme.
- Set `--bg-top`, `--bg-bottom`, `--accent`, `--text`, `--muted`, `--ink`, `--surface-bg`,
  `--button-active-bg`, `--button-active-color`, `--play-bg` and `--play-color`. That is enough for a
  whole color theme.

## 4. Propose it

Ask them before you publish anything in their name. Then open **one pull request with one file**, or two
when a theme comes with a new color theme:

```sh
gh repo fork onlyfourhundredthree/4.fy --clone
cd 4.fy
git switch -c theme/night-drive
cp /path/to/themes/night-drive.css themes/
git add themes/night-drive.css
git commit -m "Theme: Night Drive"
git push -u origin theme/night-drive
gh pr create --repo onlyfourhundredthree/4.fy --title "Theme: Night Drive" --body-file description.md
```

- **Title**: `Theme: Night Drive`, or `Color theme: Neon Rain`. For a change to one that is there already,
  with the new version: `Theme: Night Drive 1.1.0`.
- **Description**: two to four plain sentences. What it is about, where its colors come from, with a link
  if it is a palette of somebody else, and that an assistant wrote it, if one did. For a change, what is
  different and why.
- Nothing else belongs into the pull request: no pictures and no changes to the app. The project takes
  the pictures of a theme itself, and adds the picture of the author and the dates.
- With Rust installed, `cargo test -p rustify themes` runs the same checks as GitHub.

Give them the link to the pull request. If a check fails there, its message names the line that is wrong:
correct the file and push again. Once it is merged, it is in the gallery within about half an hour.
