import type { NextConfig } from "next";

const nextConfig: NextConfig = {
  /* config options here */
  cacheComponents: true,
  partialPrefetching: true,
  // @anchor-lang/core's browser bundle requires "fs" in NodeWallet (Node-only, unused here).
  turbopack: {
    resolveAlias: { fs: { browser: "./lib/browser-fs-stub.ts" } },
  },
  // Build with NEXT_PUBLIC_API_URL=/shadow-api so other devices reach the read API through this port.
  async rewrites() {
    return [{ source: "/shadow-api/:path*", destination: "http://127.0.0.1:8787/:path*" }];
  },
  // The attack lab moved to "Why it can't be gamed".
  async redirects() {
    return [{ source: "/attack-lab", destination: "/why", permanent: false }];
  },
};

export default nextConfig;
