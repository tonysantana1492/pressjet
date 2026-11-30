/** Mount a preview that always downloads the PDF revision currently displayed. */
export function mountPreview(container, render, { onResult = () => {} } = {}) {
  const dom = container.ownerDocument;
  const iframe = dom.createElement("iframe");
  iframe.title = "PDF preview";
  const download = dom.createElement("a");
  download.textContent = "Download PDF";
  download.download = "preview.pdf";
  download.hidden = true;
  container.append(download, iframe);
  let revision = 0;
  let url;
  let disposed = false;

  return {
    async update(input) {
      if (disposed) return;
      const current = ++revision;
      download.hidden = true;
      download.removeAttribute("href");
      let result;
      try {
        result = await render(input);
      } catch (error) {
        if (current === revision && !disposed) onResult({ revision: current, error });
        return;
      }
      if (current !== revision || disposed) return;
      const previous = url;
      url = URL.createObjectURL(new Blob([result.pdf], { type: "application/pdf" }));
      iframe.src = download.href = url;
      download.hidden = false;
      if (previous) URL.revokeObjectURL(previous);
      onResult({ revision: current, diagnostics: result.diagnostics });
    },
    dispose() {
      disposed = true;
      iframe.remove();
      download.remove();
      if (url) URL.revokeObjectURL(url);
      url = undefined;
    },
  };
}
