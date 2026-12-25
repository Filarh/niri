This page documents all top-level options that don't otherwise have dedicated pages.

Here are all of these options at a glance:

```kdl
spawn-at-startup "waybar"
spawn-at-startup "alacritty"
spawn-sh-at-startup "qs -c ~/source/qs/MyAwesomeShell"

prefer-no-csd

screenshot-path "~/Pictures/Screenshots/Screenshot from %Y-%m-%d %H-%M-%S.png"

environment {
    QT_QPA_PLATFORM "wayland"
    DISPLAY null
}

cursor {
    xcursor-theme "breeze_cursors"
    xcursor-size 48

    hide-when-typing
    hide-after-inactive-ms 1000
}

overview {
    zoom 0.5
    backdrop-color "#262626"

    workspace-shadow {
        // off
        softness 40
        spread 10
        offset x=0 y=10
        color "#00000050"
    }
}

xwayland-satellite {
    // off
    path "xwayland-satellite"
}

clipboard {
    disable-primary
}

hotkey-overlay {
    skip-at-startup
    hide-not-bound
}

config-notification {
    disable-failed
}

blur {
    // off
    passes 3
    offset 3.0
    noise 0.02
    saturation 1.5
}

oil {
    // off
    radius 8
    brush 1.0
    letters 0.6
    max-fps 15
    mask-threshold 0.1
    spread 0
    reveal-ms 300
    overview-backdrop 0
    overview-workspaces 0
    noise 0
    saturation 1.1
}
```

### `spawn-at-startup`

Add lines like this to spawn processes at niri startup.

`spawn-at-startup` accepts a path to the program binary as the first argument, followed by arguments to the program.

This option works the same way as the [`spawn` key binding action](./Configuration:-Key-Bindings.md#spawn), so please read about all its subtleties there.

```kdl
spawn-at-startup "waybar"
spawn-at-startup "alacritty"
```

Note that running niri as a systemd session supports xdg-desktop-autostart out of the box, which may be more convenient to use.
Thanks to this, apps that you configured to autostart in GNOME will also "just work" in niri, without any manual `spawn-at-startup` configuration.

### `spawn-sh-at-startup`

<sup>Since: 25.08</sup>

Add lines like this to run shell commands at niri startup.

The argument is a single string that is passed verbatim to `sh`.
You can use shell variables, pipelines, `~` expansion and everything else as expected.

See detailed description in the docs for the [`spawn-sh` key binding action](./Configuration:-Key-Bindings.md#spawn-sh).

```kdl
// Pass all arguments in the same string.
spawn-sh-at-startup "qs -c ~/source/qs/MyAwesomeShell"
```

### `prefer-no-csd`

This flag will make niri ask the applications to omit their client-side decorations.

If an application will specifically ask for CSD, the request will be honored.
Additionally, clients will be informed that they are tiled, removing some rounded corners.

With `prefer-no-csd` set, applications that negotiate server-side decorations through the xdg-decoration protocol will have focus ring and border drawn around them *without* a solid colored background.

> [!NOTE]
> Unlike most other options, changing `prefer-no-csd` will not entirely affect already running applications.
> It will make some windows rectangular, but won't remove the title bars.
> This mainly has to do with niri working around a [bug in SDL2](https://github.com/libsdl-org/SDL/issues/8173) that prevents SDL2 applications from starting.
>
> Restart applications after changing `prefer-no-csd` in the config to fully apply it.

```kdl
prefer-no-csd
```

### `screenshot-path`

Set the path where screenshots are saved.
A `~` at the front will be expanded to the home directory.

The path is formatted with `strftime(3)` to give you the screenshot date and time.

Niri will create the last folder of the path if it doesn't exist.

```kdl
screenshot-path "~/Pictures/Screenshots/Screenshot from %Y-%m-%d %H-%M-%S.png"
```

You can also set this option to `null` to disable saving screenshots to disk.

```kdl
screenshot-path null
```

### `environment`

Override environment variables for processes spawned by niri.

```kdl
environment {
    // Set a variable like this:
    // QT_QPA_PLATFORM "wayland"

    // Remove a variable by using null as the value:
    // DISPLAY null
}
```

Note that these variables do not propagate to the systemd global environment, so tools and applications started by systemd do not see them.
In particular, if you start a desktop shell like DankMaterialShell through systemd, then use its built-in application launcher, the apps won't see these environment variables.

If you want all processes to see the environment variables, you can set them in your login shell config instead (i.e. `~/.bash_profile`).
The `niri-session` shell script runs through the login shell and imports all environment variables to systemd before starting niri.
Keep in mind that all compositors will see variables set in the login shell, not just niri.

### `cursor`

Change the theme and size of the cursor as well as set the `XCURSOR_THEME` and `XCURSOR_SIZE` environment variables.

```kdl
cursor {
    xcursor-theme "breeze_cursors"
    xcursor-size 48
}
```

Themes can have variants of cursors for when a mouse button is pressed.
They are named like the cursor with a `_pressed` suffix: for example, `default_pressed`.

A theme regenerated in place, for example with new colors, is loaded again on the next config reload.

#### `hide-when-typing`

<sup>Since: 0.1.10</sup>

If set, hides the cursor when pressing a key on the keyboard.

> [!NOTE]
> This setting might interfere with games running in Wine in native Wayland mode that use mouselook, such as first-person games.
> If your character's point of view jumps down when you press a key and move the mouse simultaneously, try disabling this setting.

```kdl
cursor {
    hide-when-typing
}
```

#### `hide-after-inactive-ms`

<sup>Since: 0.1.10</sup>

If set, the cursor will automatically hide once this number of milliseconds passes since the last cursor movement.

```kdl
cursor {
    // Hide the cursor after one second of inactivity.
    hide-after-inactive-ms 1000
}
```

### `overview`

<sup>Since: 25.05</sup>

Settings for the [Overview](./Overview.md).

#### `zoom`

Control how much the workspaces zoom out in the overview.
`zoom` ranges from 0 to 0.75 where lower values make everything smaller.

```kdl
// Make workspaces four times smaller than normal in the overview.
overview {
    zoom 0.25
}
```

#### `backdrop-color`

Set the backdrop color behind workspaces in the overview.
The backdrop is also visible between workspaces when switching.

The alpha channel for this color will be ignored.

```kdl
// Make the backdrop light.
overview {
    backdrop-color "#777777"
}
```

You can also set the color per-output [in the output config](./Configuration:-Outputs.md#backdrop-color).

#### `workspace-shadow`

Control the shadow behind workspaces visible in the overview.

Settings here mirror the normal [`shadow` config in the layout section](./Configuration:-Layout.md#shadow), so check the documentation there.

Workspace shadows are configured for a workspace size normalized to 1080 pixels tall, then zoomed out together with the workspace.
Practically, this means that you'll want bigger spread, offset, and softness compared to window shadows.

```kdl
// Disable workspace shadows in the overview.
overview {
    workspace-shadow {
        off
    }
}
```

### `xwayland-satellite`

<sup>Since: 25.08</sup>

Settings for integration with [xwayland-satellite](https://github.com/Supreeeme/xwayland-satellite).

When a recent enough xwayland-satellite is detected, niri will create the X11 sockets and set `DISPLAY`, then automatically spawn `xwayland-satellite` when an X11 client tries to connect.
If Xwayland dies, niri will keep watching the X11 socket and restart `xwayland-satellite` as needed.
This is very similar to how built-in Xwayland works in other compositors.

`off` disables the integration: niri won't create an X11 socket and won't set the `DISPLAY` environment variable.

`path` sets the path to the `xwayland-satellite` binary.
By default, it's just `xwayland-satellite`, so it's looked up like any other non-absolute program name.

```kdl
// Use a custom build of xwayland-satellite.
xwayland-satellite {
    path "~/source/rs/xwayland-satellite/target/release/xwayland-satellite"
}
```

### `clipboard`

<sup>Since: 25.02</sup>

Clipboard settings.

Set the `disable-primary` flag to disable the primary clipboard (middle-click paste).
Toggling this flag will only apply to applications started afterward.

```kdl
clipboard {
    disable-primary
}
```

### `hotkey-overlay`

Settings for the "Important Hotkeys" overlay.

#### `skip-at-startup`

Set the `skip-at-startup` flag if you don't want to see the hotkey help at niri startup.

```kdl
hotkey-overlay {
    skip-at-startup
}
```

#### `hide-not-bound`

<sup>Since: 25.08</sup>

By default, niri will show the most important actions even if they aren't bound to any key, to prevent confusion.
Set the `hide-not-bound` flag if you want to hide all actions not bound to any key.

```kdl
hotkey-overlay {
    hide-not-bound
}
```

You can customize which binds the hotkey overlay shows using the [`hotkey-overlay-title` property](./Configuration:-Key-Bindings.md#custom-hotkey-overlay-titles).

### `config-notification`

<sup>Since: 25.08</sup>

Settings for the config created/failed notification.

Set the `disable-failed` flag to disable the "Failed to parse the config file" notification.
For example, if you have a custom one.

```kdl
config-notification {
    disable-failed
}
```

### `blur`

<sup>Since: 26.04</sup>

Blur configuration that affects all background blur.

See the [window effects page](./Window-Effects.md) for an overview of background effects.

```kdl
// These are the default values:
blur {
    // off
    passes 3
    offset 3
    noise 0.02
    saturation 1.5
}
```

#### `off`

By default, blur is available on request by a window or layer surface (via the `ext-background-effect` protocol).
You can also enable it manually with the `blur true` background effect [window](./Configuration:-Window-Rules.md#background-effect) or [layer](./Configuration:-Layer-Rules.md#background-effect) rule.

Setting the `off` flag will disable all blur, both requested by the window, and configured in window rules.

```kdl
blur {
    off
}
```

#### `passes` and `offset`

`passes` controls the number of downsample/upsample passes for dual kawase blur.
More passes produce a larger, smoother blur, but cost more GPU resources.

`offset` is the pixel offset multiplier for each pass.
Offset `1` is the original dual kawase blur.
Larger values produce a smoother blur, at no additional GPU cost.

However, setting `offset` too big will produce visual artifacts.
You will need to increase `passes` to be able to use a bigger `offset` without artifacts.

When configuring blur, try increasing `offset` first (since it doesn't cause any extra GPU load) until you start getting artifacts.
Then, if you still need smoother blur, increase `passes` by 1.
Keep doing this until you get the desired visuals. 

```kdl
blur {
    passes 3
    offset 3.0
}
```

#### `noise`

Amount of noise to add on top of the blur.

This is helpful to reduce color banding artifacts.

```kdl
blur {
    noise 0.02
}
```

#### `saturation`

Color saturation applied to the blurred background.

Values above `1` increase saturation; values below `1` reduce it.

```kdl
blur {
    saturation 1.5
}
```

### `fullscreen-reveal`

<sup>Since: next release</sup>

Reveals controls over a fullscreen window when the pointer rests at the top edge of the screen, similar to fullscreen apps on macOS.
A small pill with buttons to exit fullscreen and to close the window slides in under the top edge, and the top layer-shell layer (for example, your bar) is shown over the fullscreen window, so that you can reach it.
Moving the pointer away hides them again after a moment.

This is useful for apps that don't show their own controls in fullscreen.

```kdl
fullscreen-reveal {
    on
    delay-ms 400
    hide-delay-ms 1000
    controls true
    reveal-top-layer true
    top-layer-oil-strength 2.0
    // top-layer-tint "#1d1010a0"
    oil true
    exit-label "Exit fullscreen"
    close-label "Close"
    background-color "#1e1e1ecc"
    text-color "#ffffff"
}
```

- `on`: enables the feature, which is off by default.
- `delay-ms`: how long the pointer has to rest at the top edge before revealing.
- `hide-delay-ms`: how long after the pointer leaves the revealed area before hiding.
- `controls`: whether to show the pill with the buttons.
- `reveal-top-layer`: whether to show the top layer over the fullscreen window.
- `top-layer-oil-strength`: minimum `oil-strength` for top layer surfaces with the oil effect while they are revealed over the fullscreen window, from 0 to 4.
  The fullscreen window often has text right below the bar, which shorter strokes turn into ghostly glyphs; longer strokes smear it instead.
- `top-layer-tint`: color to mix the oil paint of those top layer surfaces towards, by the color's alpha, while they are revealed over the fullscreen window.
  High-contrast text below can still show through as smudges even with long strokes; a tint close to the bar's own background color (e.g. at 60% alpha) hides it.
  Off by default.
- `oil`: whether to paint the background behind the pill with the [oil paint effect](#oil).
- `exit-label`, `close-label`: the button labels.
- `background-color`, `text-color`: the colors of the pill.

### `pointer-light`

<sup>Since: next release</sup>

Makes the pointer a light at a low angle that brings out the relief of the paint around it: the strokes of the oil effect, painted edges, the wallpaper, and the contents of windows and panels.

Off by default.
There's no light over fullscreen windows, on the lock screen, or in the screenshot UI.

```kdl
pointer-light {
    on
    radius 160
    strength 1.0
    glaze 0.25
    color "#ffffff"
    max-fps 60
}
```

- `radius`: how far the light reaches, in logical pixels.
- `strength`: how strong the light is, from 0 to 4.
- `glaze`: how much better the paint below a translucent surface shows where it's lit, from 0 to 1.
- `color`: color of the glints. White by default.
- `max-fps`: how many times per second the light can follow the pointer, 0 for no limit.

Moving the light repaints the area around the pointer, but doesn't compute the oil effect again.
Nothing is repainted while the pointer rests.

### `oil`

<sup>Since: next release</sup>

Configuration of the oil paint background effect, which repaints the background with curved brush strokes that follow the shapes in it.

The filter is enabled with the `oil true` background effect [window](./Configuration:-Window-Rules.md#background-effect) or [layer](./Configuration:-Layer-Rules.md#background-effect) rule.
See the [window effects page](./Window-Effects.md#oil-paint) for an overview.

```kdl
// These are the default values:
oil {
    // off
    radius 8
    brush 1.0
    letters 0.6
    max-fps 15
    mask-threshold 0.1
    spread 0
    reveal-ms 300
    overview-backdrop 0
    overview-workspaces 0
    noise 0
    saturation 1.1
}
```

#### `off`

Setting the `off` flag disables the oil paint effect everywhere, even where it's enabled in window and layer rules.

```kdl
oil {
    off
}
```

#### `radius`

Size of the brush strokes, in length and width; `8` is the normal size.
To make only the length bigger, use `oil-strength` in the background effect rule.

Smaller strokes are slightly more expensive, since more of them are needed.

```kdl
oil {
    radius 8
}
```

#### `sharpness`, `downsample` and `levels`

Settings of an earlier version of the filter.
They are still accepted, but have no effect.

#### `brush`

Strength of the relief of the paint, as if lit from the top left.
Set to `0` for flat strokes.

```kdl
oil {
    brush 1.0
}
```

#### `letters`

How visible text behind a surface stays, from `0` to `1`.

Text is too thin for brush strokes, and would turn into blots of its color.
Instead, niri takes it out of the picture and sketches some of it back with a dry brush, mostly around the center of the painting, so that it doesn't compete with the text in front.

Set to `0` to treat text like the rest of the picture, which is slightly cheaper.

```kdl
oil {
    letters 0.6
}
```

#### `max-fps`

The maximum rate at which the oil painting follows the contents behind a surface, when they change continuously (for example, a video or a window being dragged behind a panel).
In between, the previous painting is reused, and once the contents stop changing, a single extra frame lets the painting catch up with them.
A painting doesn't need to follow at the full frame rate, and this makes the effect much cheaper.
Big surfaces follow at a lower rate than this, down to about 10 fps at one megapixel.
Set to `0` to recompute on every frame.

This only applies to non-xray oil paint; with xray, the painted background is computed once and reused anyway.

```kdl
oil {
    max-fps 15
}
```

#### `mask-threshold`

The oil paint effect only shows where the surface itself is more opaque than this, from `0` to `1`.
Fully transparent parts of a surface keep showing the untouched content behind it.
Raise it if faint client-side shadows around a panel get painted.

```kdl
oil {
    mask-threshold 0.1
}
```

#### `spread`

How far the oil paint goes past what a surface shows, in logical pixels, from `0` to `32`.

With `0`, the painting ends exactly where the surface does, so a surface that is a box also gets a box of oil.
Otherwise, a patch is sketched around whatever the surface shows with a few quick strokes: they reach out by different lengths, `spread` on average and twice as much at most, and join what's close together, like the rows of a menu.
There's always paint behind the contents, so that they stay readable.
The strokes are different every time a surface appears, and stay as they are while it's open.

Corner radii don't apply to the oil paint then, and pop-ups keep it off the bar or dock that they belong to.
Surfaces that set an explicit effect region through `ext-background-effect` get the effect exactly there.

It's for layer surfaces and pop-ups: windows are next to each other, so they only get it from the `oil-spread` background effect rule, which also overrides this for layer surfaces and pop-ups.

```kdl
oil {
    spread 13
}

layer-rule {
    match namespace="^waybar$"

    background-effect {
        oil true
        // Less for the bar itself.
        oil-spread 4
    }

    popups {
        background-effect {
            oil true
            oil-spread 20
        }
    }
}
```

The patch is computed only when the contents of the surface change, at a quarter of the resolution.
The painting itself gets as much bigger as the patch, though, and its cost grows along.
It's also painted again whenever what's behind it changes, so prefer `oil-spread 0` for bars and docks that are always there and whose patch would get onto the windows next to them.

#### `reveal-ms`

When a surface with the oil paint effect appears, the painting is applied along brush strokes over this many milliseconds, instead of popping in at full strength.
When the surface itself fades in or out (for example a notification sliding in), the painting follows its opacity stroke by stroke, and while a window opens or closes, it follows the opening or closing animation.
When a layer-shell surface or one of its pop-ups with the effect closes, niri keeps its last frame for the same time, fading it out while the painting dissolves along brush strokes.
Set to `0` to disable these transitions.

```kdl
oil {
    reveal-ms 300
}
```

#### `overview-backdrop` and `overview-workspaces`

Strength of the oil paint effect in the [overview](./Overview.md), as the length of the brush strokes relative to the other oil settings, from `0` (off) to `4`.
`overview-backdrop` applies to the backdrop around the workspaces, and `overview-workspaces` to the background visible inside the workspaces, where no windows cover it.
The painting follows the overview opening and closing, and nothing is computed while the overview is closed.

```kdl
oil {
    overview-backdrop 2.0
    overview-workspaces 0.6
}
```

#### `noise` and `saturation`

Default noise and color saturation applied to the oil-painted background, same as for [`blur`](#blur).
They can be overridden per window and layer with the `noise` and `saturation` background effect rules.

```kdl
oil {
    noise 0
    saturation 1.1
}
```
