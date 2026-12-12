// Content-Disposition for a download (RFC 6266 / RFC 5987): a header value may hold only Latin-1, so the name
// goes twice: an ASCII fallback for old clients, and the exact UTF-8 name, percent-encoded, in filename*.
export function attachment(name: string): string {
  const fallback = name.normalize('NFKD').replace(/[^\x20-\x7e]/g, '').replace(/["\\]/g, '_').trim() || 'download';
  const exact = encodeURIComponent(name).replace(/['()*]/g, (c) => '%' + c.charCodeAt(0).toString(16).toUpperCase());
  return `attachment; filename="${fallback}"; filename*=UTF-8''${exact}`;
}
