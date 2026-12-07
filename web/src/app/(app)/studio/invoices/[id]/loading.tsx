import { LoadingPage, SkeletonRows } from "@/components/ui";

export default function InvoiceLoading() {
  return (
    <LoadingPage>
      <SkeletonRows rows={5} height={56} />
    </LoadingPage>
  );
}
