// SPDX-License-Identifier: Apache-2.0
export declare const SERVER_FN_PATH: "/_server";
export declare function isServerFnPath(pathname: string): boolean;
export declare function apiProxyRefusal(
  request: {
    method: string;
    secFetchSite?: string | null;
    origin?: string | null;
    hasSessionCookie: boolean;
  },
  allowedOrigins: readonly string[],
): string | null;
export declare function serverFnRefusal(
  request: {
    method: string;
    pathname: string;
    secFetchSite?: string | null;
    origin?: string | null;
    serverId?: string | null;
  },
  allowedOrigins: readonly string[],
): string | null;
