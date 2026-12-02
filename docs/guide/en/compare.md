[한국어](../ko/compare.md)

# Comparing versions

refdesk compares the text of two documents, usually two versions of the same specification. It
follows the text rather than the pages, so pages shifted by added content still line up. Changes
inside pictures are not detected.

## Starting a comparison

Any of these opens a comparison tab, with the older document on the left and the newer one on
the right:

- **View ▸ Compare Documents…**: choose **Older (left)** and **Newer (right)** from the open
  documents or with **From File…**, then click **Compare**.
- Right-click the tab of the older document and choose **Compare With ▸** and the newer document.
- In the explorer, right-click the older file and choose **Select for Compare**, then right-click
  the newer file and choose **Compare with Selected**. **Compare with Current Document** compares
  a file with the document you are reading.

The comparison runs in the background and shows its progress; **Cancel** stops it.

## Reading the result

<img src="../../images/compare.png" width="900" alt="Two versions side by side with the list of changes on the right">

1. Deleted text is marked on the left, added text on the right, and changed text on both sides,
   with the changed words emphasised. Small marks beside the scroll bars show where the changes
   are.
2. The bar above the pages shows the number of changes (`18 added · 2 removed · 17 changed`).
3. With **Sync Scrolling** on, both sides scroll together and matching places stay level. Turn it
   off to scroll one side alone.
4. **Swap Sides** exchanges the older and the newer document.

## The list of changes

1. Click **Changes** in the bar, or choose **View ▸ Change List** (`F8`), to show the list on the
   right.
2. Changes are grouped by section. Each row shows the kind, the start of the text and the page.
3. Click a row: both sides move to that change.
4. **View ▸ Next Change** (`F7`) and **Previous Change** (`Shift+F7`), or the arrows in the bar,
   step through the changes.
5. The **Added**, **Removed** and **Changed** buttons at the top of the list show or hide that kind.

## Leaving out headers, footers and margins

Repeated headers, footers and page numbers are left out automatically. When a header changes from
page to page, exclude the page edges by hand:

1. Click **Options** in the bar.
2. Under **Excluded Margins**, set **Top**, **Bottom**, **Left** or **Right** as a share of the
   page. While you adjust them, the excluded bands are drawn on the pages. Words inside the bands
   are not compared.
3. **Reset All to 0** removes the margins. The same menu has **Ignore repeated headers and
   footers** and **Ignore case**.
4. **View ▸ Compare: Toggle Excluded Margin Lines** shows the edges of the bands while **Options** is
   closed.

When one of the files changes on disk, the bar says so; click **Compare Again**.
