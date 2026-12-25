### Overview

<sup>Since: 26.04</sup>

You can apply background effects to windows and layer-shell surfaces.
These include blur, oil paint, xray, saturation, and noise.
They can be enabled in the `background-effect {}` section of [window](./Configuration:-Window-Rules.md#background-effect) or [layer](./Configuration:-Layer-Rules.md#background-effect) rules.

![Screenshot with blur](./img/blur.png)

The window needs to be semitransparent for you to see the background effect (otherwise it's fully covered by the opaque window).
Focus ring and border can also cover the background effect, see [this FAQ entry](./FAQ.md#why-are-transparent-windows-tinted-why-is-the-borderfocus-ring-showing-up-through-semitransparent-windows) for how to change this.

### Blur

Windows and layer surfaces can request their background to be blurred via the [`ext-background-effect` protocol](https://wayland.app/protocols/ext-background-effect-v1).
In this case, the application will usually offer some "background blur" setting that you'll need to enable in its configuration.

You can also enable blur on the niri side with the `blur true` background effect window rule:

```kdl
// Enable blur behind the Alacritty terminal.
window-rule {
    match app-id="^Alacritty$"

    background-effect {
        blur true
    }
}

// Enable blur behind the fuzzel launcher.
layer-rule {
    match namespace="^launcher$"

    background-effect {
        blur true
    }
}
```

Blur enabled via the window rule will follow the window corner radius set via [`geometry-corner-radius`](./Configuration:-Window-Rules.md#geometry-corner-radius).
On the other hand, blur enabled through `ext-background-effect` will exactly follow the shape requested by the window.
If the window or layer has clientside rounded corners or other complex shape, it should set a corresponding blur shape through `ext-background-effect`, then it will get correctly shaped background blur without any manual niri configuration.

Windows can also blur their pop-up menus using `ext-background-effect`.
On the niri side, you can do it with a `popups` block inside [`window-rule`](./Configuration:-Window-Rules.md#popups) and [`layer-rule`](./Configuration:-Layer-Rules.md#popups).
See those wiki pages for examples and limitations.

Global blur settings are configured in the [`blur {}` config section](./Configuration:-Miscellaneous.md#blur) and apply to all background blur.

### Oil paint

<sup>Since: next release</sup>

The oil paint effect repaints the background behind a window or layer surface as an oil painting, with curved brush strokes that follow the shapes in it.
The filter flattens the background into patches of paint elongated along the direction of the edges, while keeping the edges themselves crisp, and adds a brush texture with bristle streaks that follow the strokes.

Enable it with the `oil true` background effect rule:

```kdl
// Paint the background behind the bar and the launcher, including their pop-ups.
layer-rule {
    match namespace="^waybar$"
    match namespace="^launcher$"

    background-effect {
        oil true
    }

    popups {
        background-effect {
            oil true
        }
    }
}

// Paint whatever is behind semitransparent Alacritty windows.
window-rule {
    match app-id="^Alacritty$"

    background-effect {
        oil true
        xray false
    }
}
```

The oil paint effect works in both xray and non-xray mode, and like blur, it enables xray by default.
With xray, the oil-painted wallpaper is computed once and reused, so it is nearly free.
With `xray false`, the effect paints whatever is actually behind the surface, but it is recomputed whenever the contents underneath change, and only for the area covered by the surface.

Unlike blur, the oil paint effect only shows where the surface itself is not (nearly) fully transparent, see [`mask-threshold`](./Configuration:-Miscellaneous.md#mask-threshold).
This way, the fully transparent parts of a surface keep showing the untouched content behind it, for example a dock that hides by becoming transparent, a notification daemon with a large transparent surface, or faint shadows around a panel or pop-up menu drawn by the client.
To have it go past the surface in loose brush strokes instead of ending in the shape of a box, set [`spread`](./Configuration:-Miscellaneous.md#spread).
If niri can't tell what a surface shows, it draws no oil paint rather than a box of it.
Surfaces that set an explicit effect region through `ext-background-effect` get the effect in that region instead.

When both `oil` and `blur` are enabled for a surface (for example, because the app requests blur through `ext-background-effect`), the oil paint effect is used instead of blur.

Global oil paint settings, such as the brush size, are configured in the [`oil {}` config section](./Configuration:-Miscellaneous.md#oil).
On weak GPUs, keep `radius` small and `downsample` at `2` or more, and prefer enabling it on small surfaces like bars and docks.

### Xray

Xray makes the window background "see through" to your wallpaper, ignoring any other windows below.
You can enable it with `xray true` background effect [window](./Configuration:-Window-Rules.md#background-effect) or [layer](./Configuration:-Layer-Rules.md#background-effect) rule.

Xray is automatically enabled by default if any other background effect (like blur) is active.
This is because it's much more efficient: with xray active, niri only needs to blur the background once, and then can reuse this blurred version with no extra work (since the wallpaper changes very rarely).

If you have an animated wallpaper, xray will still have to recompute blur every frame, but that happens once and shared among all windows, rather than recomputed separately for each window.

#### Non-xray effects (experimental)

You can disable xray with `xray false` background effect window rule.
This gives you the normal kind of blur where everything below a window is blurred.
Keep in mind that non-xray blur and other non-xray effects are more expensive as niri has to recompute them any time you move the window, or the contents underneath change.

> [!WARNING]
> Non-xray effects are currently experimental because they have some known limitations.
>
> - They disappear during window open/close animations and while dragging a tiled window.
> Fixing this requires a refactor to the niri rendering code to defer offscreen rendering, and possibly other refactors.

### Implementation notes

The `ext-background-effect` protocol supports any wl_surface.
We currently implement it only for toplevels, layer surfaces, and pop-ups, which should cover the vast majority of what's actually used by applications.

For pop-ups, effects default to *non-xray* because pop-ups generally appear on top of windows.

In particular, the following surface types don't support `ext-background-effect`.
They can be implemented as the need arises.

- Subsurfaces. Would require implementing `clip-to-geometry` support for background effects.
- Lock surfaces. Not useful as it would just show our red locked session background.
- Cursor and drag-and-drop icon.
The main challenge here will be screencasts where the cursor is rendered separately.
This is problematic because non-xray effects require rendering the whole scene in one go rather than separately.
