-- "trigger" runs trigger() on every menu click, with no checkmark to fall out of step.
function descriptor()
    return {
        title = "PiP Mode",
        version = "3.0.0",
        author = "Sudharsan",
        shortdesc = "PiP Mode",
        description = "Float the playing video in a small window that stays on top",
        capabilities = { "trigger" },
    }
end

-- The plugin listens to this variable once a video has played.
function trigger()
    vlc.var.trigger_callback(vlc.object.libvlc(), "pip-toggle")
end
