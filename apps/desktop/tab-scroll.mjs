// Both panes keep native horizontal scrolling for touchpads and focus navigation.
// A range in the next grid row handles pointer dragging and keyboard scrolling.
export function setupTabScroll(viewport) {
    const strip = viewport.firstElementChild;
    const gutter = viewport.nextElementSibling;
    let activeKey;

    function syncPosition() {
        gutter.valueAsNumber = viewport.scrollLeft;
    }

    function revealActive() {
        const tab = strip.querySelector(".tab.active");
        if (!tab) return;
        const bounds = viewport.getBoundingClientRect();
        const item = tab.getBoundingClientRect();
        if (item.left < bounds.left) viewport.scrollLeft -= Math.ceil(bounds.left - item.left);
        else if (item.right > bounds.right) viewport.scrollLeft += Math.ceil(item.right - bounds.right);
    }

    function resize() {
        const width = viewport.clientWidth;
        const total = viewport.scrollWidth;
        gutter.hidden = !width || total <= width;
        if (gutter.hidden) return;
        gutter.max = total - width;
        const thumb = Math.max(24, Math.round(width * width / total));
        gutter.style.setProperty("--thumb-width", Math.min(thumb, width - 1) + "px");
        revealActive();
        syncPosition();
    }

    // Tab lists are rebuilt on background updates, too. Preserve manual scrolling
    // when the selected document or chat hasn't changed.
    new MutationObserver(() => {
        const title = strip.querySelector(".tab.active .tab-title");
        const key = title?.id || title?.title;
        // WebKit can reset scrollLeft while replaceChildren empties the strip.
        // The range still holds the pre-render position until the scroll event.
        if (!gutter.hidden && !viewport.scrollLeft) viewport.scrollLeft = gutter.valueAsNumber;
        if (key !== activeKey) revealActive();
        activeKey = key;
    }).observe(strip, {childList: true, subtree: true});

    const sizes = new ResizeObserver(resize);
    sizes.observe(viewport);
    sizes.observe(strip);
    viewport.addEventListener("scroll", syncPosition);
    gutter.addEventListener("input", () => { viewport.scrollLeft = gutter.valueAsNumber; });

    function wheel(event) {
        if (gutter.hidden || event.ctrlKey || event.metaKey) return;
        // Let the viewport handle native horizontal gestures and Shift+wheel.
        if (event.currentTarget === viewport && (event.deltaX || event.shiftKey)) return;
        const delta = event.deltaX || event.deltaY;
        if (!delta) return;
        event.preventDefault();
        const unit = event.deltaMode === 1 ? 16 : event.deltaMode === 2 ? viewport.clientWidth : 1;
        viewport.scrollLeft += delta * unit;
    }
    viewport.addEventListener("wheel", wheel, {passive: false});
    gutter.addEventListener("wheel", wheel, {passive: false});
}

// Use pointer capture so native file drops in the desktop webview stay enabled.
export function setupTabDrag(strip, move) {
    let drag;
    let frame;
    let suppressClick = false;
    function clearMarker() {
        drag.marker?.classList.remove("drop-before", "drop-after");
        drag.marker = null;
    }
    function position() {
        const {x, y, source} = drag;
        clearMarker();
        const viewport = strip.closest(".tab-scroll");
        const bounds = viewport.getBoundingClientRect();
        if (!strip.contains(source) || y < bounds.top || y > bounds.bottom ||
            x < bounds.left || x > bounds.right) return;
        const scroll = x < bounds.left + 24 ? -10 : x > bounds.right - 24 ? 10 : 0;
        if (scroll) {
            const previous = viewport.scrollLeft;
            viewport.scrollLeft += scroll;
            if (previous !== viewport.scrollLeft) frame = requestAnimationFrame(position);
        }
        const items = [...strip.children];
        const from = items.indexOf(source);
        const before = items.findIndex(item => {
            const rect = item.getBoundingClientRect();
            return x < (rect.left + rect.right) / 2;
        });
        const slot = before < 0 ? items.length : before;
        const to = slot > from ? slot - 1 : slot;
        if (to === from) return;
        drag.marker = items[to];
        drag.marker.classList.add(to < from ? "drop-before" : "drop-after");
    }
    function end(event) {
        if (!drag || drag.pointer !== event.pointerId) return;
        const {source, marker, active} = drag;
        cancelAnimationFrame(frame);
        clearMarker();
        source.classList.remove("dragging");
        drag = null;
        if (!active || event.type !== "pointerup") return;
        suppressClick = true;
        const items = [...strip.children];
        if (items.includes(source) && items.includes(marker)) move(items.indexOf(source), items.indexOf(marker));
    }
    strip.addEventListener("pointerdown", event => {
        suppressClick = false;
        if (drag || !event.isPrimary || event.button !== 0 || event.target.closest(".tab-close")) return;
        const source = event.target.closest(".tab");
        if (!source || strip.children.length < 2) return;
        drag = {source, pointer: event.pointerId, start: event.clientX};
    });
    strip.addEventListener("pointermove", event => {
        if (!drag || drag.pointer !== event.pointerId) return;
        if (!drag.active) {
            if (!(event.buttons & 1)) return end(event);
            if (Math.abs(event.clientX - drag.start) < 5) return;
            strip.setPointerCapture(event.pointerId);
            drag.active = true;
            drag.source.classList.add("dragging");
        }
        drag.x = event.clientX;
        drag.y = event.clientY;
        cancelAnimationFrame(frame);
        position();
    });
    strip.addEventListener("pointerleave", event => { if (!drag?.active) end(event); });
    for (const name of ["pointerup", "pointercancel", "lostpointercapture"]) strip.addEventListener(name, end);
    strip.addEventListener("click", event => {
        if (suppressClick && event.detail) {
            event.preventDefault();
            event.stopImmediatePropagation();
        }
        suppressClick = false;
    }, true);
}
