// Each invocation runs one native connection. A retry is useful only while
// the same video session is still live and clipboard sharing is requested.
export function createClipboardSession(
  invoke: (enabled: boolean, revision: number) => Promise<boolean>,
) {
  let requested = true;
  let streaming = false;
  // Older hosts do not advertise clipboard permission.
  let hostEnabled = true;
  let active = false;
  let revision = Date.now();
  let timer: ReturnType<typeof setTimeout> | undefined;

  function apply() {
    const current = ++revision;
    void invoke(active, current).then(retry => {
      if (retry && active && revision === current) {
        timer = setTimeout(apply, 1200);
      }
    }).catch(() => {}); // A destroyed webview cannot invoke Tauri again.
  }

  function update() {
    const next = requested && streaming && hostEnabled;
    if (active === next) return;
    active = next;
    clearTimeout(timer);
    apply();
  }

  return {
    stream(ready: boolean, permission?: boolean) {
      streaming = ready;
      if (!ready) hostEnabled = true;
      else if (typeof permission === "boolean") hostEnabled = permission;
      update();
    },
    host(enabled: boolean) { hostEnabled = enabled; update(); },
    enable(enabled: boolean) { requested = enabled; update(); },
  };
}
