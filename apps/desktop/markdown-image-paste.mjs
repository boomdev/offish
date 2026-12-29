import {StateEffect, StateField} from "@codemirror/state";
import {EditorView} from "@codemirror/view";

const MAX_IMAGE_BYTES = 4 * 1024 * 1024;
const RASTER_TYPES = new Set(["image/png", "image/jpeg", "image/gif", "image/webp"]);

export const setPasteTarget = StateEffect.define();
export const pasteTarget = StateField.define({
    create: () => null,
    update(value, transaction) {
        for (const effect of transaction.effects) {
            if (effect.is(setPasteTarget)) return effect.value;
        }
        return value && {...value, range: value.range.map(transaction.changes, 1)};
    },
});

export function clipboardImage(data) {
    for (const item of data?.items ?? []) {
        if (item.kind !== "file" || !item.type.startsWith("image/")) continue;
        const file = item.getAsFile();
        if (file) return file;
    }
    return Array.from(data?.files ?? []).find(file => file.type.startsWith("image/"));
}

export function imagePasteExtension(paste) {
    return [pasteTarget, EditorView.domEventHandlers({
        paste(event, view) {
            if (view.state.readOnly || event.target.closest?.("input, textarea")) return false;
            const image = clipboardImage(event.clipboardData);
            if (!image) return false;
            paste(image, view);
            return true;
        },
    })];
}

export async function readClipboardImage(file) {
    let image = file;
    if (!RASTER_TYPES.has(file.type) || file.size > MAX_IMAGE_BYTES) {
        const url = URL.createObjectURL(file);
        try {
            const source = new Image();
            source.src = url;
            await source.decode();
            const canvas = document.createElement("canvas");
            const context = canvas.getContext("2d");
            if (!context) throw new Error("The clipboard image could not be converted.");
            const scale = Math.min(1, 2400 / Math.max(source.naturalWidth, source.naturalHeight));
            for (const factor of [scale, scale / 2]) {
                canvas.width = Math.max(1, Math.round(source.naturalWidth * factor));
                canvas.height = Math.max(1, Math.round(source.naturalHeight * factor));
                context.drawImage(source, 0, 0, canvas.width, canvas.height);
                image = await new Promise(resolve => canvas.toBlob(resolve, "image/webp", .9));
                if (image && image.size <= MAX_IMAGE_BYTES) break;
            }
        } finally {
            URL.revokeObjectURL(url);
        }
    }
    if (!image || image.size > MAX_IMAGE_BYTES) throw new Error("The clipboard image could not be reduced to 4 MiB.");
    return new Promise((resolve, reject) => {
        const reader = new FileReader();
        reader.onload = () => resolve(reader.result.slice(reader.result.indexOf(",") + 1));
        reader.onerror = () => reject(reader.error);
        reader.readAsDataURL(image);
    });
}
