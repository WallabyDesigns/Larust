// Larust SPA-navigation client runtime. No build step, no npm, no CDN -
// vendored in full and served at GET /__larust_spa/runtime.js, version-
// locked to the installed larust-spa crate.
//
// Unlike wire-runtime.js/push-runtime.js (larust-live), there is no server-
// side rendering path here at all: every navigation fetches the exact same
// full HTML page an ordinary request would get, and this script extracts
// what changed via DOMParser - no fragment endpoint, no content
// negotiation. See docs/MACROS.md's `@spa` section for the full design and
// its stated v1 limitations.
//
// v1 scope: intercepts same-origin <a href> clicks and <form> submits
// (GET and mutating alike), swapping the single #__larust_spa_root region
// wholesale (a plain innerHTML replace, not a diff-patch - deliberately
// not wire-runtime.js's own positional patcher, which is built for one
// structurally-stable component subtree, not two unrelated pages) and
// updating <title> + browser history. Explicitly out of scope for v1: any
// <head> reconciliation beyond <title>, multipart/form-data (file upload)
// forms (always a real, native submission), prefetching, scroll-position
// memory, and - since no browser/JS test harness exists anywhere in this
// codebase (confirmed: no Playwright, no headless-browser setup, nothing
// under crates/larust-cli/src/dev.rs) - any automated test coverage at
// all; this is verified only by manual/E2E testing against a real browser,
// the same as wire-runtime.js/push-runtime.js are today.
//
// A third event, `larust:spa:validation-error` (dispatched on `document`,
// detail `{ url, message, errors }`), fires when a mutating form's
// response is a 422 - see `submitForm`'s own comment for why that status
// specifically is handled separately from every other non-2xx response
// (provably safe to not resubmit at all, unlike a genuine 500).
//
// Two more extension points for page-specific JS, dispatched on
// `document` around every swap (see `swapInto`):
//   - `larust:spa:navigating` - fires just BEFORE the old content is
//     replaced. This is the only chance a widget initialized on the
//     outgoing content (a map, a chart, anything holding a live reference
//     to a DOM node about to be destroyed) gets to tear itself down -
//     otherwise its listeners on `window`/`document` (as opposed to
//     listeners on its own now-discarded element, which just vanish) leak
//     silently across every navigation.
//   - `larust:spa:navigated` - fires just AFTER the new content lands,
//     for anything that needs to (re)initialize against it.
// Ordinary `<script>` tags inside the swapped region ARE re-executed on
// every swap (see `executeScripts` below) - plain `.innerHTML` assignment
// alone would leave them inert (standard, spec'd behavior), so this file
// explicitly clones each one into a fresh element to force it to run,
// same technique Turbo/htmx use, and does so ONE AT A TIME IN ORDER - a
// src script's next sibling isn't even inserted until that script has
// actually finished loading, so a page's own inline script can safely
// depend on a library tag listed just above it in the same swap, exactly
// as it could if the browser had parsed the page fresh. A `src` script is
// only fetched and run once per unique absolute URL for the lifetime of
// the page - the first time it's encountered, whether that's the initial
// document or a later swap - so a shared library tag repeated on every
// page's content region doesn't get re-downloaded and re-executed on
// every navigation. Inline scripts have no such identity to dedupe on and
// are re-run every time they appear, matching the intent of putting
// page-specific init code directly in the page's own content.
(function () {
    "use strict";

    var SPA_ROOT_ID = "__larust_spa_root";
    // A second, entirely optional sync target: a plain HTML id an app can
    // place on its own layout markup (e.g. `<header id="__larust_spa_header">`)
    // for anything OUTSIDE the main content region that still depends on
    // per-request state - session/auth-conditional nav links, an
    // active-tab class, an unread-count badge. This is a convention, not
    // a template directive: there's no parser/codegen involvement at all,
    // just this fixed id name this script also looks for on both sides of
    // a swap. An app that doesn't use the id gets no second sync - the
    // main content region works exactly as it always has. See
    // docs/MACROS.md's `@spa` section for the full rationale and the
    // event-delegation requirement this places on anything living inside
    // that region.
    var SPA_HEADER_ID = "__larust_spa_header";
    // Escape hatch: place on an <a>/<form> itself, or any ancestor
    // container, to blanket-exclude a whole subtree (a nav widget, a
    // third-party embed) from interception with one mechanism - same
    // "closest() from either the element or a wrapper" spirit as
    // wire-runtime.js's own `wire:ignore`, just a plain `data-` attribute
    // since this isn't tied to the `wire:` namespace at all.
    var IGNORE_ATTR = "data-spa-ignore";
    // Further optional sync targets, by key, for a layout whose shell
    // differs between page families (two panels with their own topbar,
    // logo link and colour stylesheet): an element carrying
    // `data-spa-region="<key>"` gets the attributes and contents of the
    // fetched page's element with the same key; one carrying
    // `data-spa-attrs="<key>"` gets its attributes only (for `<body>`,
    // whose contents are the whole page; or a `<link>`). The keys must
    // match on both pages - a page whose set of keys differs is a
    // different layout, so the swap falls back to a real navigation.
    // Regions live outside the root and header (which replace their own
    // contents), and should not carry `x-cloak`/`x-data` themselves: their
    // own attributes are reset to the server's markup.
    var REGION_ATTR = "data-spa-region";
    var ATTRS_ATTR = "data-spa-attrs";

    // Elements by key; `null` when a key repeats (a layout the sync cannot
    // map one-to-one, so the caller falls back to a real navigation).
    function keyedElements(doc, attr) {
        var byKey = {};
        var elements = doc.querySelectorAll("[" + attr + "]");
        for (var i = 0; i < elements.length; i++) {
            var key = elements[i].getAttribute(attr);
            if (Object.prototype.hasOwnProperty.call(byKey, key)) return null;
            byKey[key] = elements[i];
        }
        return byKey;
    }

    function sameKeys(current, fetched) {
        if (!current || !fetched) return false;
        var a = Object.keys(current).sort();
        var b = Object.keys(fetched).sort();
        return a.length === b.length && a.every(function (key, index) { return key === b[index]; });
    }

    function attributeMap(element) {
        var map = {};
        Array.prototype.forEach.call(element.attributes, function (attr) { map[attr.name] = attr.value; });
        return map;
    }

    function classTokens(value) {
        return (value || "").split(/\s+/).filter(Boolean);
    }

    // Applies the fetched element's attributes over the ones the server
    // last rendered (`__larustSpaAttrs`), leaving anything a script added
    // since alone: a removed server attribute is removed, a changed one is
    // set (unchanged values are not rewritten, so an unchanged stylesheet
    // `href` is not re-requested), and `class` is diffed by token so
    // classes toggled at runtime (a modal's scroll lock) survive.
    function syncAttributes(target, source) {
        var previous = target.__larustSpaAttrs || attributeMap(target);
        var next = attributeMap(source);
        Object.keys(previous).forEach(function (name) {
            if (name !== "class" && !(name in next)) target.removeAttribute(name);
        });
        Object.keys(next).forEach(function (name) {
            if (name === "class") return;
            if (previous[name] !== next[name] || target.getAttribute(name) === null) target.setAttribute(name, next[name]);
        });
        var oldClasses = classTokens(previous["class"]);
        var newClasses = classTokens(next["class"]);
        oldClasses.forEach(function (token) {
            if (newClasses.indexOf(token) === -1) target.classList.remove(token);
        });
        newClasses.forEach(function (token) { target.classList.add(token); });
        target.__larustSpaAttrs = next;
    }

    // The server markup and attributes each synced element was last filled
    // from: a region whose fetched markup is unchanged keeps its live DOM
    // (and Alpine state). Seeded from the initial document; if Alpine has
    // already run, the first swap may refill a region once.
    Array.prototype.forEach.call(document.querySelectorAll("[" + REGION_ATTR + "], [" + ATTRS_ATTR + "]"), function (element) {
        element.__larustSpaAttrs = attributeMap(element);
        if (element.hasAttribute(REGION_ATTR)) element.__larustSpaSource = element.innerHTML;
    });

    function getRoot() {
        // Defensive, not expected in practice: the script is only ever
        // emitted (via @larustscripts) for a page whose own resolved tree
        // actually uses @spa, so the id should always be present. Guards
        // against a stale cached script running on a page that changed.
        return document.getElementById(SPA_ROOT_ID);
    }

    // Every absolute `src` URL that has ever been fetched-and-run once,
    // across the page's whole lifetime (seeded from the initial document,
    // grown by every swap thereafter) - never reset, so a library tag
    // repeated on every page's content region only ever loads once.
    var loadedScriptSrcs = new Set();
    Array.prototype.forEach.call(document.querySelectorAll("script[src]"), function (script) {
        try {
            loadedScriptSrcs.add(new URL(script.getAttribute("src"), location.href).href);
        } catch (e) {
            // Unparseable src (rare) - nothing to dedupe on, leave it out.
        }
    });

    // Replaces every <script> under `root`, one at a time and in document
    // order, with a freshly created element carrying the same
    // attributes/content - unlike the inert <script> elements `.innerHTML`
    // just inserted, the browser actually executes these. See this file's
    // header comment for the dedupe rule.
    //
    // Processed sequentially, NOT via a plain forEach, because a src
    // script's `async = false` only orders it relative to *other src
    // scripts* - it does nothing to delay a *following inline* script,
    // which the spec runs synchronously the instant it's inserted,
    // regardless of any still-loading src script queued earlier in the
    // same batch. A page whose inline script depends on a library tag
    // listed just above it in the same swap (a very ordinary thing to
    // write, since a parser-inserted page would guarantee exactly that
    // order) would see the library as undefined. So the next script isn't
    // even created until the current one has actually finished: an inline
    // script executes synchronously as part of its own `replaceWith` call
    // (safe to continue immediately after), while a src script's next
    // step waits for its `load` (or `error`, so one broken script doesn't
    // wedge the rest of the page) event.
    function executeScripts(root) {
        var scripts = Array.prototype.slice.call(root.querySelectorAll("script"));
        var index = 0;

        function next() {
            if (index >= scripts.length) return;
            var old = scripts[index++];
            var src = old.getAttribute("src");
            if (src) {
                var absolute;
                try {
                    absolute = new URL(src, location.href).href;
                } catch (e) {
                    absolute = src;
                }
                if (loadedScriptSrcs.has(absolute)) {
                    next();
                    return;
                }
                loadedScriptSrcs.add(absolute);
            }

            var fresh = document.createElement("script");
            fresh.async = false;
            Array.prototype.forEach.call(old.attributes, function (attr) {
                fresh.setAttribute(attr.name, attr.value);
            });

            if (!src) {
                fresh.textContent = old.textContent;
                old.replaceWith(fresh);
                next();
                return;
            }

            fresh.addEventListener("load", next);
            fresh.addEventListener("error", next);
            old.replaceWith(fresh);
        }

        next();
    }

    function isSameOrigin(url) {
        try {
            return new URL(url, location.href).origin === location.origin;
        } catch (e) {
            return false;
        }
    }

    // Returns false (let the browser handle it natively) for every case
    // native navigation semantics should win: modifier-clicks, a non-
    // primary mouse button, an explicit target, a download link, an
    // opted-out subtree, a cross-origin link, or a pure in-page
    // "#fragment" scroll link (no reason to intercept those at all).
    function shouldInterceptLink(anchor, event) {
        if (event.defaultPrevented) return false;
        if (event.button !== 0) return false;
        if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return false;
        if (anchor.target && anchor.target !== "_self") return false;
        if (anchor.hasAttribute("download")) return false;
        if (anchor.closest("[" + IGNORE_ATTR + "]")) return false;

        var href = anchor.getAttribute("href") || "";
        if (!href || href.charAt(0) === "#") return false;
        if (!isSameOrigin(anchor.href)) return false;

        var current = new URL(location.href);
        var target = new URL(anchor.href, location.href);
        if (target.pathname === current.pathname && target.search === current.search && target.hash) {
            // Same page, only the hash differs - a real in-page anchor
            // link; let the browser's native scroll-to-anchor run.
            return false;
        }

        return true;
    }

    function shouldInterceptForm(form) {
        if (form.closest("[" + IGNORE_ATTR + "]")) return false;
        // File uploads: always a real, native submission - see this
        // file's own header comment for why this is an explicit, accepted
        // v1 exclusion rather than an oversight.
        if ((form.enctype || "").toLowerCase() === "multipart/form-data") return false;
        if (!isSameOrigin(form.action || location.href)) return false;
        return true;
    }

    // Builds the { url, init } fetch() call for a form submission.
    // Critically serializes via URLSearchParams, not a raw FormData: fetch
    // sends a FormData body as multipart/form-data, which would silently
    // break both CSRF verification (crates/larust-http/src/csrf.rs checks
    // an application/x-www-form-urlencoded body field, same as a native
    // browser form submit already does) and ordinary FormRequest field
    // decoding for every intercepted, non-upload form.
    function buildFormRequest(form, submitter) {
        var method = (form.getAttribute("method") || "GET").toUpperCase();
        var formData = new FormData(form);
        if (submitter && submitter.name) {
            formData.append(submitter.name, submitter.value);
        }
        var params = new URLSearchParams(formData);

        if (method === "GET") {
            var url = new URL(form.action || location.href, location.href);
            url.search = params.toString();
            return { url: url.toString(), init: { method: "GET", redirect: "follow" } };
        }

        return {
            url: form.action || location.href,
            init: { method: method, body: params, redirect: "follow" },
        };
    }

    // Shared by both the link and form success paths. `finalUrl` is the
    // fetch response's own post-redirect URL, not the originally-clicked
    // href/action - this is what makes the address bar/back-button
    // correct for Laravel/Larust's own redirect-after-POST pattern
    // (including "validation failed, redirected back with flashed
    // errors," which needs no special-casing since it's structurally
    // identical to a success redirect, just different final HTML).
    function swapInto(finalUrl, html, pushHistory) {
        var doc = new DOMParser().parseFromString(html, "text/html");
        var newRoot = doc.getElementById(SPA_ROOT_ID);
        var root = getRoot();
        // A real navigation instead of a swap. On back/forward the URL has
        // already moved, so re-setting `location.href` to it would not
        // reliably load anything: reload instead (see `onPopState`).
        function fallBack() {
            if (pushHistory) {
                location.href = finalUrl;
            } else {
                location.reload();
            }
        }
        if (!newRoot || !root) {
            // The final URL landed somewhere not using @spa at all (or
            // this page's own root vanished) - nothing safe to swap into;
            // fall back to a real navigation rather than guessing.
            fallBack();
            return;
        }
        var regions = keyedElements(document, REGION_ATTR);
        var newRegions = keyedElements(doc, REGION_ATTR);
        var attrTargets = keyedElements(document, ATTRS_ATTR);
        var newAttrTargets = keyedElements(doc, ATTRS_ATTR);
        if (!sameKeys(regions, newRegions) || !sameKeys(attrTargets, newAttrTargets)) {
            // A different layout - see REGION_ATTR's own comment above.
            fallBack();
            return;
        }

        document.dispatchEvent(
            new CustomEvent("larust:spa:navigating", { detail: { url: finalUrl } })
        );

        // Attributes first, so a changed stylesheet starts loading before
        // the new content is shown.
        Object.keys(attrTargets).forEach(function (key) {
            syncAttributes(attrTargets[key], newAttrTargets[key]);
        });

        document.title = doc.title;
        root.innerHTML = newRoot.innerHTML;
        executeScripts(root);

        // Optional second region - see SPA_HEADER_ID's own comment above.
        // Only synced when BOTH the current page and the freshly fetched
        // one have it; an app that hasn't opted in (or a destination page
        // that genuinely lacks a header, if that's ever legitimate) just
        // skips this, same fallback-free spirit as the main root's own
        // "swap what's there" behavior.
        var header = document.getElementById(SPA_HEADER_ID);
        var newHeader = doc.getElementById(SPA_HEADER_ID);
        if (header && newHeader) {
            header.innerHTML = newHeader.innerHTML;
            executeScripts(header);
        }

        Object.keys(regions).forEach(function (key) {
            var region = regions[key];
            var fetched = newRegions[key];
            syncAttributes(region, fetched);
            if (region.__larustSpaSource === fetched.innerHTML) return;
            region.__larustSpaSource = fetched.innerHTML;
            region.innerHTML = fetched.innerHTML;
            executeScripts(region);
        });

        if (pushHistory) {
            history.pushState({ __larustSpa: true }, "", finalUrl);
            window.scrollTo(0, 0);
        }

        document.dispatchEvent(
            new CustomEvent("larust:spa:navigated", { detail: { url: finalUrl } })
        );
    }

    // GET-only path, used for both link clicks and popstate (with a
    // different `onFailure` in each case - see `onPopState` below for why
    // it can't just reuse this function's own default). Any network error
    // or non-2xx *final* status (fetch already followed redirects) falls
    // back to a real browser navigation - safe here specifically because
    // GET has no mutation side effect to risk repeating.
    function navigate(url, pushHistory, onFailure) {
        var fail = onFailure || function () { location.href = url; };
        fetch(url, { redirect: "follow" })
            .then(function (response) {
                if (!response.ok) {
                    fail();
                    return null;
                }
                return response.text().then(function (html) {
                    swapInto(response.url, html, pushHistory);
                });
            })
            .catch(fail);
    }

    // Mutating-form path. Per this feature's own accepted v1 tradeoff: a
    // non-2xx final response falls back to a real, native resubmission
    // (form.submit(), which does not re-fire the `submit` listener, so it
    // can't loop) - for a POST/PUT/PATCH/DELETE form specifically, this
    // carries a small, accepted risk of double-submitting if the original
    // fetch attempt had already partially succeeded server-side before
    // returning an error status.
    //
    // 422 is handled separately, below, rather than falling into that
    // same resubmit path: `#[derive(FormRequest)]`'s validation runs
    // BEFORE the handler ever does (confirmed in
    // crates/larust-validation/src/errors.rs - it always returns a plain
    // `{"message": ..., "errors": {...}}` JSON body, never a redirect),
    // so a 422 can never represent a partially-applied mutation - it's
    // provably safe to just not resubmit at all. Resubmitting natively
    // would only reproduce the identical failure while also landing the
    // user on a raw JSON page (true even without `@spa` - this framework
    // has no HTML-flash-on-validation-failure path today). Instead the
    // parsed error body is handed to the page via a
    // `larust:spa:validation-error` event, so app code can render it
    // inline if it wants to; if nothing listens, the failure is silent
    // but at least no longer destructive.
    function submitForm(form, submitter) {
        var built = buildFormRequest(form, submitter);
        fetch(built.url, built.init)
            .then(function (response) {
                if (response.status === 422) {
                    return response
                        .json()
                        .then(function (body) {
                            document.dispatchEvent(
                                new CustomEvent("larust:spa:validation-error", {
                                    detail: {
                                        url: response.url,
                                        message: body.message,
                                        errors: body.errors,
                                    },
                                })
                            );
                        })
                        .catch(function () {
                            // The 422 body wasn't the expected JSON shape
                            // (e.g. a hand-written route returning 422 for
                            // some other reason) - fall back to the
                            // generic non-2xx path rather than silently
                            // dropping a real failure.
                            form.submit();
                        });
                }
                if (!response.ok) {
                    form.submit();
                    return null;
                }
                return response.text().then(function (html) {
                    swapInto(response.url, html, true);
                });
            })
            .catch(function () {
                form.submit();
            });
    }

    function onDocumentClick(event) {
        var anchor = event.target.closest("a[href]");
        if (!anchor) return;
        if (!shouldInterceptLink(anchor, event)) return;
        event.preventDefault();
        navigate(anchor.href, true);
    }

    function onDocumentSubmit(event) {
        // Mirrors `shouldInterceptLink`'s own defaultPrevented check
        // (above) - a page can register its own submit listener directly
        // on a <form> (fired during the event's "at target" phase, always
        // before this delegated document-level listener even sees it) to
        // do its own fetch/validation; this listener must not also race
        // it with a second, competing request to the same endpoint.
        if (event.defaultPrevented) return;
        var form = event.target;
        if (!(form instanceof HTMLFormElement)) return;
        if (!shouldInterceptForm(form)) return;
        event.preventDefault();
        submitForm(form, event.submitter);
    }

    function onPopState() {
        // The browser has already moved the history pointer - re-fetch and
        // swap without pushing a new entry (`pushHistory: false`). On
        // failure, reload rather than `navigate`'s own default
        // `location.href = url` fallback: the pointer already moved, so
        // re-setting `location.href` to the same URL wouldn't reliably
        // force a fresh navigation the way `location.reload()` does.
        navigate(location.href, false, function () {
            location.reload();
        });
    }

    document.addEventListener("click", onDocumentClick);
    document.addEventListener("submit", onDocumentSubmit);
    window.addEventListener("popstate", onPopState);

    // State-shape consistency for the very first back-navigation, so an
    // entry pushed by this script and the page's own initial load look the
    // same to `popstate`.
    history.replaceState({ __larustSpa: true }, "", location.href);
})();
