import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { ConfirmDialog } from "./ConfirmDialog";

function setup() {
  const onConfirm = vi.fn();
  const onDismiss = vi.fn();
  render(
    <ConfirmDialog
      request={{
        title: "Delete all data?",
        body: "This cannot be undone.",
        confirmLabel: "Delete",
        onConfirm
      }}
      onDismiss={onDismiss}
    />
  );
  return { onConfirm, onDismiss, user: userEvent.setup() };
}

describe("ConfirmDialog", () => {
  it("names the action and takes focus on the confirming button", () => {
    setup();
    expect(screen.getByRole("alertdialog", { name: "Delete all data?" })).toBeInTheDocument();
    expect(screen.getByText("This cannot be undone.")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Delete" })).toHaveFocus();
  });

  it("confirms and closes when the confirming button is pressed", async () => {
    const { onConfirm, onDismiss, user } = setup();
    await user.click(screen.getByRole("button", { name: "Delete" }));
    expect(onConfirm).toHaveBeenCalledOnce();
    expect(onDismiss).toHaveBeenCalledOnce();
  });

  it.each([
    [
      "Cancel",
      (user: ReturnType<typeof userEvent.setup>) =>
        user.click(screen.getByRole("button", { name: "Cancel" }))
    ],
    ["Escape", (user: ReturnType<typeof userEvent.setup>) => user.keyboard("{Escape}")],
    [
      "a click on the backdrop",
      (user: ReturnType<typeof userEvent.setup>) => user.click(screen.getByRole("presentation"))
    ]
  ])("closes without confirming on %s", async (_, act) => {
    const { onConfirm, onDismiss, user } = setup();
    await act(user);
    expect(onDismiss).toHaveBeenCalled();
    expect(onConfirm).not.toHaveBeenCalled();
  });

  it("stays open when the dialog body itself is clicked", async () => {
    const { onDismiss, user } = setup();
    await user.click(screen.getByText("This cannot be undone."));
    expect(onDismiss).not.toHaveBeenCalled();
  });
});
