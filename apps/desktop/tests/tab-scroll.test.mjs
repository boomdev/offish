import assert from "node:assert/strict";
import {test} from "node:test";
import {setupTabDrag, setupTabScroll} from "../tab-scroll.mjs";

function tabBar(t) {
    const {MutationObserver, ResizeObserver} = globalThis;
    let redraw, resize;
    globalThis.MutationObserver = class { constructor(fn) { redraw = fn; } observe() {} };
    globalThis.ResizeObserver = class { constructor(fn) { resize = fn; } observe() {} };
    t.after(() => Object.assign(globalThis, {MutationObserver, ResizeObserver}));

    const viewport = new EventTarget();
    const gutter = new EventTarget();
    const active = {title: "First", x: 0, getBoundingClientRect() {
        const left = this.x - viewport.scrollLeft;
        return {left, right: left + 90};
    }};
    Object.assign(viewport, {
        firstElementChild: {querySelector: () => active},
        nextElementSibling: gutter,
        clientWidth: 200, scrollWidth: 600, scrollLeft: 0,
        getBoundingClientRect() { return {left: 0, right: this.clientWidth}; },
    });
    gutter.style = {setProperty(key, value) { this[key] = value; }};
    setupTabScroll(viewport);
    resize();
    redraw();
    return {viewport, gutter, active, redraw, resize};
}

test("the gutter tracks overflow, dragging and active tab changes across redraws", t => {
    const {viewport, gutter, active, redraw, resize} = tabBar(t);
    assert.equal(gutter.hidden, false);
    assert.equal(gutter.max, 400);
    assert.equal(gutter.style["--thumb-width"], "67px");
    gutter.valueAsNumber = 150;
    gutter.dispatchEvent(new Event("input"));
    assert.equal(viewport.scrollLeft, 150);
    // WebKit can reset the viewport while replacing the children.
    viewport.scrollLeft = 0;
    redraw();
    assert.equal(viewport.scrollLeft, 150);
    Object.assign(active, {title: "Last", x: 510});
    redraw();
    assert.equal(viewport.scrollLeft, 400);
    viewport.dispatchEvent(new Event("scroll"));
    assert.equal(gutter.valueAsNumber, 400);
    Object.assign(active, {title: "First", x: 0});
    redraw();
    assert.equal(viewport.scrollLeft, 0);
    viewport.clientWidth = 600;
    resize();
    assert.equal(gutter.hidden, true);
});

test("wheel scrolling works over both rows and leaves native gestures and zoom alone", t => {
    const {viewport, gutter, resize} = tabBar(t);
    const wheel = (target, fields) => target.dispatchEvent(Object.assign(
        new Event("wheel", {cancelable: true}), {deltaY: 2, deltaMode: 1}, fields));
    assert.equal(wheel(viewport), false);
    assert.equal(wheel(gutter, {deltaMode: 0}), false);
    assert.equal(viewport.scrollLeft, 34);
    for (const gesture of [{ctrlKey: true}, {metaKey: true}, {deltaX: 4}, {shiftKey: true}]) {
        assert.equal(wheel(viewport, gesture), true);
    }
    viewport.scrollWidth = viewport.clientWidth;
    resize();
    assert.equal(wheel(viewport), true);
    assert.equal(viewport.scrollLeft, 34);
});

test("dragging moves tabs in either direction and ignores clicks, close buttons and cancelled drops", t => {
    const original = globalThis.cancelAnimationFrame;
    globalThis.cancelAnimationFrame = () => {};
    t.after(() => { globalThis.cancelAnimationFrame = original; });
    const children = [0, 100, 200].map(left => ({
        getBoundingClientRect: () => ({left, right: left + 100}),
        classList: {add() {}, remove() {}},
    }));
    const events = {};
    const strip = {
        children, contains: item => children.includes(item), setPointerCapture() {},
        closest: () => ({getBoundingClientRect: () => ({left: 0, right: 400, top: 0, bottom: 37})}),
        addEventListener(name, callback) { events[name] = callback; },
    };
    const moves = [];
    setupTabDrag(strip, (from, to) => moves.push([from, to]));
    function drag(index, x, {y = 15, close = false, end = "pointerup"} = {}) {
        const pointer = {pointerId: 2, isPrimary: true, button: 0, buttons: 1, clientY: y,
            target: {closest: selector => selector === ".tab-close" ? close : children[index]}};
        events.pointerdown({...pointer, clientX: index * 100 + 50});
        events.pointermove({...pointer, clientX: x});
        events[end]({...pointer, type: end, clientX: x});
    }
    drag(0, 52);
    drag(0, 270, {close: true});
    drag(0, 270, {end: "pointercancel"});
    drag(0, 270, {y: 50});
    assert.deepEqual(moves, []);
    drag(0, 270);
    drag(2, 30);
    drag(2, 120);
    assert.deepEqual(moves, [[0, 2], [2, 0], [2, 1]]);
});
