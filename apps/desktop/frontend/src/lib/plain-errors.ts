// Errors in plain words, each with what to do next. Tools and the programs behind them (yt-dlp, ffmpeg, qpdf,
// curl) report problems in their own terms; the page shows this instead. A message nothing here knows is kept.

const rules: [RegExp, string][] = [
  [/sign in to confirm you.?re not a bot|confirm you.?re not a robot/i,
    'The site wants to check you are not a robot before it lets this download through. Wait a few minutes and try again, or update yt-dlp in Engines & dependencies.'],
  [/compatible system yt-dlp was not found/i,
    'Downloading needs yt-dlp, which is not installed. Open Engines & dependencies to add it.'],
  [/no compatible (\w+) provider/i,
    'This tool needs $1, which is not installed. Open Engines & dependencies to add it.'],
  [/unsupported url/i,
    'Box can’t download from this site. Check the link, or use Download file for a direct link to a file.'],
  [/video unavailable|this video is private|private video|has been removed/i,
    'This video can’t be opened. It may be private, removed, or blocked where you are.'],
  [/http error 404|\b404\b.*not found/i,
    'Nothing was found at that link (404). Check that it is complete and still works in your browser.'],
  [/http error 429|too many requests/i,
    'The site is limiting requests right now. Wait a few minutes and try again.'],
  [/\btimed out\b/i,
    'The site took too long to answer. Check your connection and try again.'],
  [/could not resolve host|name or service not known/i,
    'Box couldn’t reach that site. Check the address and your internet connection.'],
  [/no space left on device/i,
    'Your disk is full. Free some space, or choose another Save to folder, and try again.'],
];

export function plainError(message: string): string {
  const text = message.trim();
  for (const [pattern, plain] of rules) {
    const match = text.match(pattern);
    if (match) return plain.replace('$1', match[1] ?? '');
  }
  return text;
}
