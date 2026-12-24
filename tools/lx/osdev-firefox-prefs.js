pref("gfx.webrender.software",       true);
pref("gfx.webrender.all",            true);
pref("gfx.x11-egl.force-disabled",   false);
pref("webgl.disabled",                                        false);
pref("webgl.force-enabled",                                   true);
pref("webgl.disable-fail-if-major-performance-caveat",        true);
pref("webgl.disable-angle",                                   true);
pref("webgl.enable-surface-texture",                          false);
// A canvas has to end up in shared memory for the compositor, so the GPU would only add a copy back.
pref("gfx.canvas.accelerated",                                false);
pref("layers.gpu-process.enabled",   false);
pref("media.rdd-process.enabled",    false);

pref("fission.autostart",            false);
pref("dom.ipc.processCount",         1);
// The fork server depends on passing descriptors between processes, the least tested path in the Linux layer.
pref("dom.ipc.forkserver.enable",    false);
pref("dom.ipc.processPrelaunch.enabled", false);

pref("browser.startup.page",         1);
// A page given on the command line is not opened in the first tab; the homepage is.
pref("browser.startup.homepage",     "file:///ffpage.html");
pref("browser.newtabpage.enabled",   false);

// -1 uses a software timer. Waiting for Wayland frame callbacks deadlocks: the page paints only after a
// callback, and the callback comes only after a paint.
pref("layout.frame_rate",            -1);

pref("gfx.webrender.debug.profiler", false);

pref("browser.shell.checkDefaultBrowser", false);
pref("browser.aboutwelcome.enabled",      false);
pref("datareporting.policy.dataSubmissionEnabled", false);
pref("toolkit.telemetry.enabled",         false);
pref("app.update.enabled",                false);
pref("extensions.autoDisableScopes",      0);

pref("devtools.console.stdout.chrome", true);
pref("browser.dom.window.dump.enabled", true);

pref("browser.search.region",        "US");
// With no reachable service, the region lookup and the network probes below delay the first page by over two minutes.
pref("browser.region.network.url",   "");
pref("browser.region.update.enabled", false);

pref("network.captive-portal-service.enabled", false);
pref("network.connectivity-service.enabled",   false);
