// Windows only: there the reload of the engine needs `unsafe`. Brings the files of
// the page from the server, which replaces the copies that the engine keeps, and
// loads the page again. On macOS and Linux WebKit does all of it.
(async () => {
    const files = [...document.querySelectorAll("script[src], link[rel=stylesheet]")];
    const options = { cache: "reload", mode: "no-cors", credentials: "include" };
    await Promise.allSettled(files.map((file) => fetch(file.src || file.href, options)));
    location.reload();
})();
