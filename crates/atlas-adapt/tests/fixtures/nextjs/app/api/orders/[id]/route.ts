import type { NextRequest } from "next/server";

export async function GET(request: NextRequest) {
  return request.url;
}

export const PATCH = async (request: NextRequest) => request.url;

export const DELETE = "metadata";
export function get() {}
function POST() {}
export { PUT } from "./external";
