# Themes

Every `.css` file in this folder is in the gallery of the app, on its **Themes** page. There are two kinds:

- A **theme** has a line with `@base`. It starts from one of the two versions of the interface, changes its
  corners, gaps, sizes and glass, and may bring its own colors along. The page shows it with pictures, its
  author and the dates. The two versions themselves are themes as well, marked as official:
  [`liquid-glass.css`](liquid-glass.css) and [`spotify.css`](spotify.css).
- A **color theme** has no such line and only changes colors. It goes with every theme.

## Suggest one

**With an AI assistant.** Open **Themes** in Rustify, press **Copy guide for an AI** under **Suggest a
theme**, and paste it into the assistant you use. It asks what you would like, writes the theme, tries it
with you and opens the pull request. The guide is [AGENTS.md](AGENTS.md), and an assistant that can read
links only needs its address.

**By hand.**

1. Press **New theme** or **New color theme**. A copy of what you have now opens in your editor, and the
   app changes with every save. [AGENTS.md](AGENTS.md) lists everything that can be changed.
2. Put your user name on GitHub after `@author`. It is shown under the theme, with your picture.
3. Press **Suggest for everyone** on the page of your theme. GitHub opens with the file filled in, and the
   theme is on your clipboard too, in case the page comes up empty. Press **Commit changes**, and GitHub
   guides you to a pull request. You can also add `themes/<name>.css` in a pull request yourself, with the
   title `Theme: <name>` or `Color theme: <name>`.

A theme can come with colors: name a color theme after `@colors`, or write them into the theme itself. The
first choice under **Color themes** then stands for them, and everybody can still take another one.

The **Test** workflow checks that the file is complete, easy to read and has no line without effect. The
**Themes** workflow takes the pictures of a theme: they are at the end of its page, under **Artifacts**.
Once the pull request is merged, the theme is in the gallery of everybody, without a new version of the
app.

To change your theme later, raise its `@version` in the same way. People who have it see an update.

## Only for yourself

A color or two that nobody else needs belong into **Custom CSS**, under **Only for you** on the same page.
It lies over every theme and stays on your computer. [CUSTOM_CSS.md](CUSTOM_CSS.md) is the guide for it.

## How it works

The app reads one file, `themes.json` on the `theme-gallery` branch, and loads the pictures next to it. The
**Themes** workflow builds both from this folder: it starts Rustify with an invented library, puts on one
theme after the other and takes pictures of a playlist, Home, an artist and the lyrics. The dates come from
the history of the file.

A theme only holds numbers and colors: the app reads the variables it knows and nothing else, so a theme
cannot run code, load pictures or reach the network.
