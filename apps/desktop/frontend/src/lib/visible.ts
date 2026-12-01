// Calls `callback` each time `node` comes within `margin` of the visible area. Long lists use it to draw more rows
// only as you scroll, and image previews to decode only when they are about to be seen.
export function onVisible(node: Element, callback: () => void, margin = '240px'): () => void {
  if (typeof IntersectionObserver === 'undefined') {
    callback();
    return () => {};
  }
  const observer = new IntersectionObserver((entries) => {
    if (entries.some((entry) => entry.isIntersecting)) callback();
  }, { rootMargin: margin });
  observer.observe(node);
  return () => observer.disconnect();
}
