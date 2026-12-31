// SPDX-License-Identifier: Apache-2.0
import qrcode from "qrcode-generator";
import { Show } from "solid-js";

/** The one-time response is the only source of the QR, setup key and recovery codes.
 * Render here so no URI is sent to an image service or added to the no-JS flash cookie
 * a second time as a much larger encoded image. A failed render leaves manual setup usable.
 */
function setupQr(uri: string) {
  try {
    const qr = qrcode(0, "M");
    qr.addData(uri);
    qr.make();
    return qr.createDataURL(4);
  } catch {
    return undefined;
  }
}

export default function FactorQr(props: { uri: string }) {
  return (
    <Show
      when={setupQr(props.uri)}
      fallback={<p class="dash-note">QR code unavailable. Enter the setup key manually.</p>}
    >
      {(image) => (
        <img
          data-testid="workspace-factor-qr"
          src={image()}
          alt="Scan this QR code with your authenticator app"
        />
      )}
    </Show>
  );
}
