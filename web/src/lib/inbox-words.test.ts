import { describe, expect, it } from "vitest";

import { channelLabel, whoIs } from "./inbox-words";

describe("inbox display words", () => {
  it("formats Instagram threads cleanly when phone is null", () => {
    expect(
      whoIs({
        channel: "instagram",
        contact_name: null,
        profile_name: "Rhea",
        external_handle: "rhea.dances",
        external_user_id: "ig_123",
        phone: null,
      }),
    ).toBe("Rhea (@rhea.dances)");

    expect(
      whoIs({
        channel: "instagram",
        contact_name: "Meena",
        profile_name: "Rhea",
        external_handle: "rhea.dances",
        external_user_id: "ig_123",
        phone: "+919811100001",
      }),
    ).toBe("Meena");

    expect(channelLabel("instagram")).toBe("Instagram");
    expect(channelLabel("whatsapp")).toBe("WhatsApp");
  });
});
