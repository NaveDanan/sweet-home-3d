package com.eteks.sweethome3d.io;

import com.eteks.sweethome3d.tools.ResourceURLContent;
import com.eteks.sweethome3d.tools.SimpleURLContent;
import com.eteks.sweethome3d.tools.URLContent;
import java.io.File;
import java.net.URL;
import java.util.Base64;

/** Prints the official Java home-entry digest and logical size for a fixture. */
public final class ContentDigestOracle {
  public static void main(String[] args) throws Exception {
    URL archive = new File(args[0]).toURI().toURL();
    URL entry = new URL("jar:" + archive + "!/" + args[1]);
    URLContent content;
    if (args.length > 2 && "archive".equals(args[2])) {
      content = new URLContent(entry);
    } else if (args.length > 2 && "resource".equals(args[2])) {
      content = new ResourceURLContent(entry, true);
    } else if (args.length > 2 && "simple".equals(args[2])) {
      content = new SimpleURLContent(entry);
    } else {
      content = new HomeURLContent(entry);
    }
    ContentDigestManager manager = ContentDigestManager.getInstance();
    System.out.println(Base64.getEncoder().encodeToString(manager.getContentDigest(content)));
    System.out.println(manager.getContentSize(content));
  }
}
