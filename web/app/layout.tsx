import type { Metadata, Viewport } from "next";
import { Cal_Sans, Inter, Martian_Mono } from "next/font/google";
import "@solana/wallet-adapter-react-ui/styles.css";
import "./globals.css";
import { Providers } from "@/components/Providers";
import { themeInitScript } from "@/lib/theme";

// Cal.com's pairing: Cal Sans for display (one weight), Inter for UI; a mono only for wallet addresses.
const display = Cal_Sans({ subsets: ["latin"], weight: ["400"], variable: "--font-display" });
const ui = Inter({ subsets: ["latin"], weight: ["300", "400", "500", "600", "700"], variable: "--font-ui" });
const addr = Martian_Mono({ subsets: ["latin"], weight: ["400"], variable: "--font-addr" });

export const metadata: Metadata = {
  title: "Shadow · Fade the whales",
  description: "Back or Fade top Phoenix traders in 5-minute rounds. Test money on Solana devnet.",
};

export const viewport: Viewport = { width: "device-width", initialScale: 1 };

/** Fonts, theme and wallet providers only. The landing page and the app each bring their own shell: app/(marketing), app/(app). */
export default function RootLayout({ children }: LayoutProps<"/">) {
  return (
    <html lang="en" className={`${display.variable} ${ui.variable} ${addr.variable}`} suppressHydrationWarning>
      <head>
        <script dangerouslySetInnerHTML={{ __html: themeInitScript }} />
      </head>
      <body>
        <Providers>{children}</Providers>
      </body>
    </html>
  );
}
