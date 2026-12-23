import { chromium } from "playwright";
import assert from "node:assert/strict";

const base = process.env.FRONTEND_BASE_URL || "https://localhost:8080";
const username = process.env.E2E_ADMIN_USER || "admin";
const password = process.env.E2E_ADMIN_PASS || "admin123";
const ignoreHTTPSErrors = base.startsWith("https://");
const browser = await chromium.launch({ headless: true });
const context = await browser.newContext({ ignoreHTTPSErrors, locale: "ja-JP" });
const page = await context.newPage();

try {
  await page.goto(base + "/attendance", { waitUntil: "domcontentloaded" });
  await page.waitForURL("**/login", { timeout: 15000 });

  await page.goto(base + "/login", { waitUntil: "domcontentloaded" });
  await page.fill("#username", username);
  await page.fill("#password", password);
  const summaryResponse = page.waitForResponse((response) =>
    response.url().includes("/attendance/me/summary") && response.request().method() === "GET",
  );
  await page.click('button[type="submit"]');
  await page.waitForURL("**/dashboard", { timeout: 15000 });
  assert.equal((await summaryResponse).status(), 200, "dashboard summary API");
  await page.getByRole("heading", { name: "今月のサマリー" }).waitFor();

  const attendanceResponse = page.waitForResponse((response) =>
    response.url().includes("/api/attendance/status") && response.request().method() === "GET",
  );
  await page.goto(base + "/attendance", { waitUntil: "domcontentloaded" });
  assert.equal((await attendanceResponse).status(), 200, "attendance status API");
  await page.getByRole("heading", { name: "勤怠", exact: true }).waitFor();

  const requestsResponse = page.waitForResponse((response) =>
    response.url().includes("/api/requests/me") && response.request().method() === "GET",
  );
  await page.goto(base + "/requests", { waitUntil: "domcontentloaded" });
  assert.equal((await requestsResponse).status(), 200, "my requests API");
  await page.getByRole("heading", { name: "申請管理" }).waitFor();
  await page.getByRole("heading", { name: "休暇申請" }).first().waitFor();

  await page.getByRole("button", { name: "ログアウト" }).first().click();
  await page.waitForURL("**/login", { timeout: 15000 });
  await page.goto(base + "/attendance", { waitUntil: "domcontentloaded" });
  await page.waitForURL("**/login", { timeout: 15000 });
  console.log("Frontend E2E passed: guard, login, attendance, requests, logout");
} catch (error) {
  console.error("Frontend E2E failed:", error);
  console.error("Final URL:", page.url());
  process.exitCode = 1;
} finally {
  await browser.close();
}
