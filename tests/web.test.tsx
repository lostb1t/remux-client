// The web app in a browser (`nsh test tests --target web`: headless Chrome), against the test
// server, as a user: the login page, Home, the places, a title's page and back, and playing The
// Matrix (a film the test server plays). Each at a desktop's size (1920 × 1080: most people watch
// on a big screen) and a phone's (390 × 844).
//
// The server and the user are in `tests/test-server.ts` (not in git; the test engine has no
// environment of its own): CI writes it from the secrets E2E_SERVER, E2E_USERNAME and
// E2E_PASSWORD, as `export const server = "…", username = "…", password = "…";`.
import { open, test } from "nsh/test";
import { password, server, username } from "./test-server";

const playButton = "text:/^(Play|Resume)$/";

/** The sizes each test runs at. */
const sizes = [
  { name: "desktop", width: 1920, height: 1080 },
  { name: "phone", width: 390, height: 844 },
];

/** Runs `steps` on `app`; when one fails, what was on screen goes to test-results/ (CI keeps
 *  it), then the failure goes on. */
async function shown(app: Awaited<ReturnType<typeof open>>, name: string, steps: () => Promise<void>) {
  try {
    await steps();
  } catch (error) {
    await app.screenshot(`test-results/${name.replace(/[^a-z0-9]+/gi, "-")}.png`).catch(() => {});
    throw error;
  }
}

const places: Record<string, string> = {
  "id:tab-home": "Home",
  "id:tab-media": "Media",
  "id:tab-discover": "Discover",
  "id:tab-live-tv": "Live TV",
};

/** Goes to a place: with the tab bar (a phone's width), or through the menu at the top left (a
 *  wide window, as a TV). */
async function go(app: Awaited<ReturnType<typeof open>>, tab: string) {
  if (app.count(tab) > 0) {
    await app.press(tab);
    return;
  }
  await app.press("label:Menu");
  await app.press(`label:${places[tab]}`);
}

/** The app, signed in at its login page, on Home. */
async function signedIn(size: { width: number; height: number }) {
  const app = await open("..", { network: "live", width: size.width, height: size.height });
  // A build with `src/config.rs` (by hand, not CI) signs itself in: Home at once.
  await app.waitFor("text:/^(Log In|Play|Resume)$/", { timeout: 30_000 });
  if (app.count("text:Log In") === 0) return app;
  await app.type("text:Server URL", server);
  await app.type("text:Username", username);
  await app.type("text:Password", password);
  await app.press("label:Log In");
  await app.waitFor(playButton, { timeout: 60_000 });
  return app;
}

for (const size of sizes) {
  test(`signs in, and goes through the places (${size.name})`, async () => {
    const app = await signedIn(size);
    await go(app, "id:tab-media");
    await app.waitFor("label:Favorites", { timeout: 15_000 });
    await go(app, "id:tab-discover");
    await app.waitFor("text:Search", { timeout: 15_000 });
    await go(app, "id:tab-live-tv");
    await app.waitFor("label:Channels", { timeout: 15_000 });
    await go(app, "id:tab-home");
    await app.waitFor(playButton, { timeout: 15_000 });
  }, 120_000);

  test(`the browser's back and forward go through the pages (${size.name})`, async () => {
    const app = await signedIn(size);
    await app.press("id:hero-picture >> nth=0");
    await app.waitFor("id:page-back", { timeout: 15_000 });
    // The browser's back: Home again, with the app.
    await app.back();
    await app.waitFor("id:page-back", { state: "gone", timeout: 5_000 });
    await app.waitFor(playButton);
    // Its forward: the title's page again.
    await app.forward();
    await app.waitFor("id:page-back", { timeout: 15_000 });
    // The page's own Back goes back in the browser too: the browser's back then leaves nothing
    // open twice.
    await app.press("id:page-back");
    await app.waitFor("id:page-back", { state: "gone", timeout: 5_000 });
    await go(app, "id:tab-media");
    await app.waitFor("label:Favorites", { timeout: 15_000 });
  }, 120_000);

  test(`a title's page from the hero, and back (${size.name})`, async () => {
    const app = await signedIn(size);
    await app.press("id:hero-picture >> nth=0");
    await app.waitFor("id:page-back", { timeout: 15_000 });
    await app.press("id:page-back");
    await app.waitFor("id:page-back", { state: "gone", timeout: 5_000 });
    await app.waitFor(playButton);
  }, 120_000);

  // A show plays its next episode (the first, for a user who has seen none): Play asks which
  // version of that episode, as for a film.
  test(`Play on a show's page plays an episode (${size.name})`, async () => {
    const app = await signedIn(size);
    await shown(app, `show-play-${size.name}`, async () => {
      await go(app, "id:tab-discover");
      await app.type("id:search", "Breaking Bad");
      await app.submit("id:search");
      const show = "id:results-shows >> label:/^Breaking Bad$/ >> nth=0";
      await app.waitFor(show, { timeout: 20_000 });
      await app.press(show);
      await app.waitFor("id:page-back", { timeout: 15_000 });
      await app.press(playButton);
      await app.waitFor("text:Version", { timeout: 30_000 });
    });
  }, 120_000);

  // A press of the hero's buttons (the watchlist, or Favorite on a server without one; and Watched,
  // which loads the title again) leaves what is under the hero as it was (the trailers went, and came
  // back once theirs were in).
  test(`the trailers stay when a title is marked (${size.name})`, async () => {
    const app = await signedIn(size);
    await shown(app, `trailers-stay-${size.name}`, async () => {
      await go(app, "id:tab-discover");
      await app.type("id:search", "The Matrix");
      await app.submit("id:search");
      const film = "id:results-movies >> label:/^The Matrix$/ >> nth=0";
      await app.waitFor(film, { timeout: 20_000 });
      await app.press(film);
      await app.waitFor("id:trailers", { timeout: 20_000 });
      // On and off again: the test user stays as it was.
      let gone = 0;
      const mark = app.count("label:Watchlist") > 0 ? "Watchlist" : "Favorite";
      for (const button of [mark, mark, "Watched", "Watched"]) {
        await app.press(`label:${button} >> nth=0`);
        for (const until = Date.now() + 4_000; Date.now() < until; ) {
          if (app.count("id:trailers") === 0) gone++;
          await new Promise((done) => setTimeout(done, 10));
        }
      }
      if (gone > 0) throw new Error(`the trailers were gone (${gone} times looked)`);
    });
  }, 120_000);

  // The title of a library's row on Home opens the library, as its tile under Media does.
  test(`a row's title on Home opens its library (${size.name})`, async () => {
    const app = await signedIn(size);
    await shown(app, `row-title-${size.name}`, async () => {
      const title = "id:row-title >> nth=0";
      await app.waitFor(title, { timeout: 20_000 });
      await app.wait(1_500);
      await app.screenshot(`test-results/hero-home-${size.name}.png`);
      await app.press(title);
      await app.waitFor("label:Back", { timeout: 15_000 });
      await app.wait(2_500);
      await app.screenshot(`test-results/hero-library-${size.name}.png`);
      await app.back();
      await app.waitFor("label:Back", { state: "gone", timeout: 5_000 });
      await app.waitFor(title);
    });
  }, 120_000);

  // A title with a long line of genres keeps to the hero's margins (on a phone the line and the
  // logo went past both sides of the screen).
  test(`the hero's title and genres keep to its margins (${size.name})`, async () => {
    const app = await signedIn(size);
    await shown(app, `hero-margins-${size.name}`, async () => {
      await go(app, "id:tab-discover");
      await app.type("id:search", "Ray Gunn");
      await app.submit("id:search");
      const film = "id:results-movies >> label:/^Ray Gunn$/ >> nth=0";
      await app.waitFor(film, { timeout: 20_000 });
      await app.press(film);
      // The page's own request is in: the genres with it.
      const line = "text:/^Movie · 2026 · .+ · / >> nth=0";
      await app.waitFor(line, { timeout: 20_000 });
      await app.wait(1_000);
      await app.screenshot(`test-results/hero-${size.name}.png`);
      const at = app.layout(line);
      if (!at) throw new Error("the genres have no layout");
      if (at.x < 20 || at.x + at.width > size.width - 20) throw new Error(`the genres go from ${at.x} to ${at.x + at.width}, of ${size.width}`);
    });
  }, 120_000);

  test(`plays The Matrix (${size.name})`, async () => {
    const app = await signedIn(size);
    await shown(app, `matrix-${size.name}`, async () => {
      await go(app, "id:tab-discover");
      await app.type("id:search", "The Matrix");
      await app.submit("id:search");
      // The film: of the Movies row (the music has The Matrix too, first at a desktop's width).
      const film = "id:results-movies >> label:/^The Matrix$/ >> nth=0";
      await app.waitFor(film, { timeout: 20_000 });
      // Its name and year under it, as in Discover's grid.
      await app.waitFor("id:results-movies >> text:1999", { timeout: 10_000 });
      await app.press(film);
      await app.waitFor("id:page-back", { timeout: 15_000 });
      await app.press(playButton);
      // Which version: the first, by what its video says.
      await app.waitFor("text:Version", { timeout: 30_000 });
      const version = "text:/Direct Play|Direct Stream|Transcode/ >> nth=0";
      await app.waitFor(version, { timeout: 30_000 });
      await app.press(version);
      await app.waitFor("label:Play or pause", { timeout: 60_000 });
      await app.press("label:Close");
      await app.waitFor("label:Play or pause", { state: "gone", timeout: 10_000 });
      await app.waitFor("id:page-back");
    });
  }, 180_000);
}

// The user's settings are the server's: one changed in Settings is there for another session,
// which loads them from the server as it signs in, even with Back pressed right after the choice
// (it went with the page: the save never got there). Put back after, so the test user stays as it
// was.
test("a subtitle setting is saved on the server", async () => {
  const openSubtitles = async (app: Awaited<ReturnType<typeof open>>) => {
    // The avatar on a phone; the menu's Settings on a wide window.
    if (app.count("label:Settings") === 0) await app.press("label:Menu");
    await app.press("label:Settings");
    await app.press("label:Audio & subtitles");
    await app.waitFor("label:/^Subtitles: /", { timeout: 15_000 });
  };
  const choose = async (app: Awaited<ReturnType<typeof open>>, mode: string) => {
    await app.press("label:/^Subtitles: /");
    await app.press(`label:${mode}`);
    await app.press("label:Back");
    await app.waitFor(`label:Subtitles: ${mode}`, { timeout: 15_000 });
  };
  const first = await signedIn(sizes[0]);
  await shown(first, "settings-subtitles-save", async () => {
    await openSubtitles(first);
    await choose(first, "Always");
  });
  const second = await signedIn(sizes[0]);
  await shown(second, "settings-subtitles-load", async () => {
    await openSubtitles(second);
    await second.waitFor("label:Subtitles: Always", { timeout: 15_000 });
    await choose(second, "Default");
    // The save of that, before the app goes.
    await new Promise((done) => setTimeout(done, 2_000));
  });
}, 180_000);

// A page of Settings opened from another goes back with a swipe to the right (on the web from
// anywhere on it: Safari keeps the left edge for its own back), and with the header's back button.
test("a settings page goes back with a swipe, and with Back (phone)", async () => {
  const app = await signedIn(sizes[1]);
  await shown(app, "settings-swipe-back", async () => {
    await app.press("label:Settings");
    await app.press("label:Audio & subtitles");
    await app.waitFor("label:Back", { timeout: 5_000 });
    await app.drag("text:/^Remembered choices/", { x: 250 });
    await app.waitFor("label:Back", { state: "gone", timeout: 5_000 });
    await app.waitFor("label:Audio & subtitles", { timeout: 5_000 });
    await app.press("label:Audio & subtitles");
    await app.waitFor("label:Back", { timeout: 5_000 });
    await app.press("label:Back");
    await app.waitFor("label:Back", { state: "gone", timeout: 5_000 });
  });
}, 120_000);
