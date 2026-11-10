import "@testing-library/jest-dom/vitest";
import { cleanup } from "@testing-library/react";
import { afterEach, vi } from "vitest";

// jsdom does not implement scrolling; the plan view scrolls itself into view.
Element.prototype.scrollIntoView = vi.fn();

afterEach(cleanup);
