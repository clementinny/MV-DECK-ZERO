# The 3D page

[`docs/index.html`](../index.html) shows the case in three dimensions: turn it, look inside, take it apart, and touch a part to read its name. The running lights and the pictures on the screen are those of the real software. Published at <https://clementinny.github.io/MV-DECK-ZERO/>.

| File | What it is |
| --- | --- |
| `viewer.js` | The source |
| `app.js` | The same with [three.js](https://threejs.org) in one file, so that the page needs nothing from elsewhere |
| `model.bin` | 354 bodies of the design model, packed: a list as JSON, then positions in 0.01 mm and triangles, all compressed with gzip |
| `*.webp` | Screens of the desktop application with simulated data |
| `../film.mp4`, `../turn.webp` | The film and the animation of the README, made from this page and from recordings of the running application on simulated data |

To build `app.js` after a change, in a folder with both packages installed (`npm install three esbuild`):

```sh
npx esbuild viewer.js --bundle --minify --format=iife --target=es2022 --legal-comments=inline --outfile=app.js
```

To look at it, serve `docs`: `python3 -m http.server --directory docs`.

The sizes of most parts are estimates until they have been measured.

three.js is under the [MIT license](https://github.com/mrdoob/three.js/blob/dev/LICENSE), copyright © 2010-2026 three.js authors.
