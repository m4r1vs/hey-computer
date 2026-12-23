/**
 * The link in the QR code. It is an Android App Link: the app opens it when it
 * is installed, a browser shows the server's static /pair page otherwise. The
 * token goes into the fragment because a browser never sends that part, so it
 * reaches no access log.
 */
export function pairingLink(origin: string, token: string): string {
  return `${origin}/pair#t=${encodeURIComponent(token)}`;
}

export function enrollCommand(origin: string, token: string): string {
  return `hey-computer enroll --url ${origin} --token ${token}`;
}
